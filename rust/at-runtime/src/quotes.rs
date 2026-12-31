//! Live order books and prices — from the market data service (/book and /price of at-data serve). Straight from the exchange (direct.rs, --direct true) only while the service is away.
//! When neither works or a value is odd: an error. The caller makes no entry, and the watch looks again on the next tick.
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
const TIMEOUT: Duration = Duration::from_secs(12);      // limit for the whole request — longer than the market data service waits for the exchange
const MAX_BODY: usize = 1 << 20;
const RETRY: Duration = Duration::from_secs(30);        // how often to try a service that is away — waiting for the timeout on every request would hold up the stop watch by as much
const FX_KEEP: Duration = Duration::from_secs(300);      // an exchange rate fetched directly (5 minutes, as in the service)

const LIMITED_S: u64 = 60;                               // how long to leave alone an exchange that blocked a direct question (same as the door of the service)

pub struct Quotes { pub held: RefCell<HashSet<String>>, pub gap: Duration, open: Cell<bool>, opened: Cell<Option<Instant>>, seen: RefCell<HashMap<String, Box<dyn Any + Send>>>, limited: RefCell<HashMap<String, Instant>>, host: String, direct: Option<Fetch>, pub down: Cell<Option<Instant>>, tried: Cell<Option<Instant>>, fx: Cell<Option<(Instant, f64)>> }      // held = what is held now · gap = how often to ask a blocking exchange directly for what is held · open = may we ask in this round · opened = the round that last asked that way · seen = answers of this round · limited = when a direct question was blocked · down = since when the service is away · tried = last failed try

impl Quotes {
    /// base = "http://marketdata:8090"
    pub fn new(base: &str) -> Self { Quotes { held: Default::default(), gap: RETRY, open: Cell::new(true), opened: Cell::new(None), seen: Default::default(), limited: Default::default(), host: base.trim_start_matches("http://").trim_end_matches('/').to_string(), direct: None, down: Cell::new(None), tried: Cell::new(None), fx: Cell::new(None) } }
    pub fn with_direct(mut self, f: Fetch) -> Self { self.direct = Some(f); self }
    /// Seconds the market data service has been away (0 once it answers). When it lasts, new entries are blocked (live.rs) — bars do not come either.
    pub fn down_s(&self) -> f64 { self.down.get().map_or(0.0, |t| t.elapsed().as_secs_f64()) }

    /// Start of a round (watch or bar decision): says what is held now. Returns whether to run this round. false = the exchange blocks us and the last round that asked is less than 30 seconds old → look at nothing and rest.
    /// must = a round that cannot be put off (decision at a bar close), so it runs whatever the interval.
    #[must_use]
    pub fn round(&self, held: impl Iterator<Item = String>, must: bool) -> bool {
        *self.held.borrow_mut() = held.collect();
        self.seen.borrow_mut().clear();
        self.open.set(must || self.opened.get().is_none_or(|t| t.elapsed() >= self.gap));
        self.open.get()
    }

    /// Only asks whether it is alive. Not without the direct way — while the service is away every request would wait for the timeout.
    pub fn pulse(&self) { if self.direct.is_some() { let _ = self.get("/health"); } }      // get notes the outage in `down`

    /// When it is thought to be away, try now instead of waiting 30 seconds (only right before a bar decision).
    pub fn look(&self) { if self.down.get().is_some() { self.tried.set(None); self.pulse() } }

    /// The market data service first. If that fails (away, its request to the exchange failed, an odd value), directly. A symbol the service refuses (404) is not asked for directly.
    /// While the exchange tells us to stop asking, only what is held, once in 30 seconds (user decision 32, 12-27) — asking on from the same IP makes the block longer, and not asking at all would blind the stops.
    /// Asking and deciding go together: a round that runs asks for all it needs, in between decisions rest too (live.rs). Blocking only the questions while decisions go on means deciding and settling with some value missing (reviews 12 to 15 found this four times, each with another value).
    /// The same question again in the same round gets the same answer.
    fn or<T: Clone + Send + 'static>(&self, what: &str, id: &str, svc: impl FnOnce() -> Res<T>, direct: impl FnOnce(Fetch) -> Res<T>) -> Res<T> {
        match (svc(), self.direct) {
            (Err(e), Some(f)) if !e.contains(": 404 ") => {
                let venue = id.split(':').next().unwrap_or("").to_string();
                if limited(&e) || self.limited.borrow().get(&venue).is_some_and(|t| t.elapsed().as_secs() < LIMITED_S) {
                    if !self.held.borrow().iter().any(|h| h == id || id.is_empty()) {      // no id = the exchange rate: with something held it is needed for closing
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

    /// The answer to a direct question: if it was blocked, leave that exchange alone for a while.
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

    /// Second part of the error = the service did answer (refused, or its request to the exchange failed). false = away or timed out.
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

    /// (bids descending, asks ascending). An empty side stays empty — the engine's check whether it can trade blocks it.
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
    /// KRW per USD. ≤ 0, an odd value or the fixed fallback (all sources failed) = an error (no decision on that tick).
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
    /// Funding settlements of a perpetual (start ≤ time ≤ end, oldest first).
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

/// (status, body) once all of it is there. The service always sends a Content-Length with JSON — without one it is an error (chunked transfer is not handled).
fn parse(buf: &[u8]) -> Res<Option<(u16, Vec<u8>)>> {
    let Some(h) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { return Ok(None) };
    let head = String::from_utf8_lossy(&buf[..h]).to_ascii_lowercase();
    let code = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or("odd HTTP status line")?;
    let n: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|x| x.trim().parse().ok()).ok_or("no Content-Length")?;
    if n > MAX_BODY { return Err("answer too large".into()) }
    Ok(buf.get(h + 4..h + 4 + n).map(|b| (code, b.to_vec())))
}
