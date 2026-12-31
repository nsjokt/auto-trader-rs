//! Every request to the outside passes this one door — the repeated accidents (12-18: an empty answer 5 times a second; 12-23: a late daily bar every 2 s, 1,000 bars each; 12-24: 2,000 quarantined bars every 0.5 s) all came from each path having its own rule for when to ask again.
//! What the door keeps: ① only `share` of the exchange's limit is used ② on 429 or 418 the whole exchange rests ③ a question whose answer was no use goes out again only after 1, 2, 4 … 60 s. curl is called nowhere else.
use crate::store::GRACE_MS;
use at_runtime::{data::Res, direct::Fetch};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

const REST_S: i64 = 60;
const BACKOFF_MAX_S: i64 = 60;
const SLOW_MS: i64 = 3_000;
/// Yahoo always sends the whole history (0.5–0.9 MB) — long, so that on a day the market is suddenly closed it is not fetched every minute (the old stock engine also used 10 minutes)
const YAHOO_MAX_S: i64 = 600;
/// While engines wait for a bar that has just closed (close + 30 s), ask again every 2 s
const FRESH_MS: i64 = 30_000;
const URGENT_MS: i64 = 20_000;

/// One thing to ask outside. key = whether it is the same question (exchange + address + symbol + interval), bar = (when the awaited bar closed, bar length) — bar collection only, first = goes out first (what an engine waits for, such as price or book; a bar just closed goes first by itself).
#[derive(Clone, Debug)]
pub struct Ask { pub key: String, pub url: String, pub bar: Option<(i64, i64)>, pub first: bool }
impl Ask {
    pub fn of(url: String) -> Self {
        let (path, args) = url.split_once('?').unwrap_or((&url, ""));
        let who: Vec<&str> = args.split('&').filter(|a| matches!(a.split('=').next(), Some("symbol" | "symbols" | "interval" | "instId" | "bar" | "instType" | "markets" | "market"))).collect();
        Ask { key: format!("{path}?{}", who.join("&")), bar: None, first: false, url }
    }
}

/// The price of an address: exchange (what rests), the group sharing a limit, window length, limit inside the window, weight of this request.
struct Toll { venue: &'static str, lane: String, window_ms: i64, cap: f64, weight: f64 }

/// Limits from the exchanges' documents (checked 2026-12-26): Binance = weight per minute per IP (futures 2,400, spot 6,000), OKX = requests per 2 s per address. An unknown address does not go out — its weight must be written here first.
fn toll(url: &str) -> Res<Toll> {
    let no = || format!("an address the request door does not know: {}", url.split('?').next().unwrap_or(""));
    let (host, path) = url.strip_prefix("https://").and_then(|u| u.split_once('/')).ok_or_else(no)?;
    let (path, args) = path.split_once('?').unwrap_or((path, ""));
    let arg = |k: &str| args.split('&').find_map(|a| a.strip_prefix(k)?.strip_prefix('='));
    let limit: u32 = arg("limit").and_then(|x| x.parse().ok()).unwrap_or(500);
    let one = arg("symbol").is_some();
    let t = |venue, lane: &str, window_ms, cap, weight| Ok(Toll { venue, lane: lane.into(), window_ms, cap, weight });
    if !args.chars().all(|c| c.is_ascii_alphanumeric() || "-_.=&%,".contains(c)) { return Err(no()) }      // the address goes into a curl config line as it is
    match (host, path) {
        ("fapi.binance.com", "fapi/v1/fundingRate") => t("binance_perp", "binance_perp/funding", 300_000, 500.0, 1.0),
        ("fapi.binance.com", p) => t("binance_perp", "binance_perp", 60_000, 2400.0, match p {
            "fapi/v1/klines" => match limit { ..=99 => 1.0, ..=499 => 2.0, ..=1000 => 5.0, _ => 10.0 },
            "fapi/v1/depth" => match limit { ..=50 => 2.0, ..=100 => 5.0, ..=500 => 10.0, _ => 20.0 },
            "fapi/v1/trades" => 5.0,
            "fapi/v1/ticker/price" => if one { 1.0 } else { 2.0 },
            "fapi/v1/ticker/24hr" => if one { 1.0 } else { 40.0 },
            "fapi/v1/time" | "fapi/v1/exchangeInfo" => 1.0,
            _ => return Err(no()),
        }),
        ("api.binance.com", p) => t("binance_spot", "binance_spot", 60_000, 6000.0, match p {
            "api/v3/klines" => 2.0,
            "api/v3/depth" => match limit { ..=100 => 5.0, ..=500 => 25.0, _ => 250.0 },
            "api/v3/trades" => 25.0,
            "api/v3/ticker/price" => if one { 2.0 } else { 4.0 },
            "api/v3/ticker/24hr" => if one { 2.0 } else { 80.0 },
            "api/v3/time" => 1.0,
            "api/v3/exchangeInfo" => 20.0,
            _ => return Err(no()),
        }),
        ("www.okx.com", p) => t("okx", &format!("okx/{p}"), 2_000, match p {
            "api/v5/market/candles" | "api/v5/market/books" => 40.0,
            "api/v5/market/history-candles" | "api/v5/market/tickers" | "api/v5/market/ticker" | "api/v5/public/instruments" => 20.0,
            "api/v5/market/trades" => 100.0,
            "api/v5/public/funding-rate-history" | "api/v5/public/time" => 10.0,
            _ => return Err(no()),
        }, 1.0),
        ("api.upbit.com", p) => t("upbit", match p {      // 10 a second per group of queries (IP)
            "v1/ticker" | "v1/ticker/all" => "upbit/ticker",
            "v1/orderbook" => "upbit/orderbook",
            _ if p.starts_with("v1/candles/") => "upbit/candle",
            _ => return Err(no()),
        }, 1_000, 10.0, 1.0),
        // No published limit — values we chose (per minute)
        ("query1.finance.yahoo.com", p) if p.starts_with("v8/finance/chart/") => t("yahoo", "yahoo", 60_000, 60.0, 1.0),
        // the check of the daily close: a rest of its own, so that a refusal there does not take the exchange rate away. Two a minute leave (10 × share 0.4 × half)
        ("api.stock.naver.com", p) if p.starts_with("chart/domestic/item/") && p.ends_with("/minute") => t("naver_minute", "naver_minute", 60_000, 10.0, 1.0),
        ("api.stock.naver.com", "marketindex/exchange/FX_USDKRW") => t("naver", "naver", 60_000, 30.0, 1.0),
        ("api.exchangerate-api.com", "v4/latest/USD") => t("exchangerate", "exchangerate", 60_000, 10.0, 1.0),
        _ => Err(no()),
    }
}

/// What looking at the answer showed. useful = was there anything new (empty answer, quarantined by the gate, 0 stored = false).
#[derive(Clone, Debug, PartialEq)]
pub enum Got { Useful, Useless, Failed, Limited(Option<i64>, String) }
#[derive(Debug, PartialEq)]
pub enum Turn { Go, Wait(i64), No(String) }

/// An hour of request counts (per minute) and the weight per minute of this IP as the exchange's headers tell it (including what other programs used)
#[derive(Default)]
struct Tally { mins: VecDeque<(i64, u64)>, used: Option<(i64, f64)> }

#[derive(Default)]
struct Again { bar: Option<i64>, wait_s: i64, next: i64 }

/// The judging part only (no clock, no network). share = our part of the exchange's limit.
pub struct Gate { share: f64, used: BTreeMap<String, VecDeque<(i64, f64)>>, rest: BTreeMap<&'static str, (i64, String)>, again: HashMap<String, Again>, tally: BTreeMap<&'static str, Tally> }
impl Gate {
    pub fn new(share: f64) -> Self { Gate { share, used: Default::default(), rest: Default::default(), again: Default::default(), tally: Default::default() } }

    /// May it go out now? Go counts it as sent.
    pub fn turn(&mut self, a: &Ask, now: i64) -> Turn {
        let r = self.look(a, now);
        if let (Turn::Go, Ok(t)) = (&r, toll(&a.url)) {
            self.used.entry(t.lane).or_default().push_back((now, t.weight));
            let (min, m) = (now.div_euclid(60_000), &mut self.tally.entry(t.venue).or_default().mins);
            match m.back_mut() { Some(x) if x.0 == min => x.1 += 1, _ => m.push_back((min, 1)) }
            while m.front().is_some_and(|x| x.0 <= min - 60) { m.pop_front(); }
        }
        r
    }
    /// Only looks (does not count).
    pub fn look(&mut self, a: &Ask, now: i64) -> Turn {
        let t = match toll(&a.url) { Ok(t) => t, Err(e) => return Turn::No(e) };
        if let Some((until, why)) = self.rest.get(t.venue).filter(|r| r.0 > now) { return Turn::No(format!("{} resting ({} s left): {why}", t.venue, (until - now) / 1000 + 1)) }
        if let Some(x) = self.again.get(&a.key).filter(|x| x.next > now && x.bar == a.bar.map(|b| b.0)) { return Turn::No(format!("the same question again in {} s", (x.next - now) / 1000 + 1)) }
        let q = self.used.entry(t.lane).or_default();
        while q.front().is_some_and(|x| x.0 <= now - t.window_ms) { q.pop_front(); }
        // An ordinary request gets only half of our share: if a backfill had filled the window when a bar closes, the bar the engines wait for would come a minute late
        let urgent = a.first || a.bar.is_some_and(|(closed, _)| (0..URGENT_MS).contains(&(now - closed)));
        let cap = (t.cap * self.share * if urgent { 1.0 } else { 0.5 }).max(t.weight);
        let mut sum: f64 = q.iter().map(|x| x.1).sum();
        if sum + t.weight <= cap { return Turn::Go }
        for (at, w) in q { sum -= *w; if sum + t.weight <= cap { return Turn::Wait(*at + t.window_ms) } }
        Turn::Wait(now + t.window_ms)
    }

    pub fn got(&mut self, a: &Ask, g: &Got, now: i64) {
        match g {
            Got::Useful => { self.again.remove(&a.key); }
            Got::Limited(s, why) => if let Ok(t) = toll(&a.url) {
                let until = now + s.unwrap_or(REST_S).max(1) * 1000;
                let r = self.rest.entry(t.venue).or_default();
                if until > r.0 { *r = (until, why.clone()) }
            },
            Got::Useless | Got::Failed => {
                let bar = a.bar.map(|b| b.0);
                let x = self.again.entry(a.key.clone()).or_default();
                if x.bar != bar { *x = Again { bar, ..Default::default() } }      // a new bar is a new question — it does not inherit the gap grown on the bar before
                x.wait_s = (x.wait_s * 2).clamp(1, if a.url.contains("yahoo") { YAHOO_MAX_S } else { BACKOFF_MAX_S });
                if let (Got::Useless, Some(c)) = (g, bar) { if now - c < FRESH_MS { x.wait_s = x.wait_s.min(2) } }
                x.next = now + x.wait_s * 1000;
                if let Some((_, step)) = a.bar { x.next = x.next.min(((now - GRACE_MS).div_euclid(step) + 1) * step + GRACE_MS) }      // never wait past the next bar close
            }
        }
        if self.again.len() > 5_000 { self.again.retain(|_, x| x.next > now) }
    }

    pub fn used(&mut self, url: &str, weight: f64, now: i64) { if let Ok(t) = toll(url) { self.tally.entry(t.venue).or_default().used = Some((now, weight)) } }

    /// Per exchange: weight used in the last minute (OKX: number of requests) and our cap, number of requests, and while resting until when and why.
    pub fn status(&self, now: i64) -> BTreeMap<&'static str, Value> {
        self.tally.iter().map(|(v, t)| {
            let lanes: BTreeMap<&String, f64> = self.used.iter().filter(|(l, _)| l.split('/').next() == Some(v)).map(|(l, q)| (l, q.iter().filter(|x| x.0 > now - 60_000).map(|x| x.1).sum())).collect();
            let (min, rest) = (now.div_euclid(60_000), self.rest.get(v).filter(|r| r.0 > now));
            let mins = || t.mins.iter().filter(|x| x.0 > min - 60);
            (*v, json!({"requests": {"last_min": mins().find(|x| x.0 == min - 1).map_or(0, |x| x.1), "max_min_1h": mins().map(|x| x.1).max().unwrap_or(0), "hour": mins().map(|x| x.1).sum::<u64>()},
                "weight_1m": lanes, "ip_weight_1m": t.used.filter(|u| u.0 > now - 60_000).map(|u| u.1), "resting": rest.is_some(), "until": rest.map(|r| r.0), "why": rest.map(|r| &r.1)}))
        }).collect()
    }
}

/// As received. status 0 = no connection (why is in err). used = weight per minute from the answer's headers (Binance).
#[derive(Clone, Debug, Default)]
pub struct Raw { pub status: u16, pub retry_after: Option<i64>, pub used: Option<f64>, pub body: Vec<u8>, pub err: String }
/// Asks many addresses at once and hands over each answer as it comes (so that a slow one does not hold up storing the other bars).
pub type Send_ = Box<dyn Fn(&[String], &mut dyn FnMut(usize, Raw)) + Send + Sync>;
pub struct Door { gate: Mutex<Gate>, send: Send_, pub clock: fn() -> i64, kept: Mutex<HashMap<String, (i64, Value)>> }

/// Not even asked (no failure)
pub(crate) const NOT_YET: &str = "no turn for this request yet (our own limit)";
/// Stops a panic here. None = panicked (Rust has already written why to stderr) — the caller counts it as a failure.
pub(crate) fn guard<T>(f: impl FnOnce() -> T) -> Option<T> { std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok() }

thread_local! { static HERE: RefCell<Option<Arc<Door>>> = const { RefCell::new(None) } }
/// Symbol information such as contract size does not change more than a few times a day
const INFO_KEEP_MS: i64 = 3_600_000;

impl Door {
    pub fn new(share: f64, send: Send_, clock: fn() -> i64) -> Self { Door { gate: Mutex::new(Gate::new(share)), send, clock, kept: Default::default() } }
    fn gate(&self) -> MutexGuard<'_, Gate> { self.gate.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn status(&self) -> BTreeMap<&'static str, Value> { self.gate().status((self.clock)()) }
    /// Would it go out at once if asked now?
    pub fn free(&self, a: &Ask) -> bool { self.gate().look(a, (self.clock)()) == Turn::Go }

    /// Asks and hands the answer to use_it (a panic counts as a failure — passed up, no gap would be set and the same question would go out every 0.2 s). use_it returns (was it useful, result) — the door sets the next gap from it, so it cannot be left out. wait_ms = how long to wait for a turn.
    pub fn ask<T>(&self, asks: &[Ask], wait_ms: i64, mut use_it: impl FnMut(usize, Value) -> (bool, Res<T>)) -> Vec<Res<T>> {
        let (end, mut out): (i64, Vec<Option<Res<T>>>) = ((self.clock)() + wait_ms, asks.iter().map(|_| None).collect());
        loop {
            let (now, mut go, mut next) = ((self.clock)(), vec![], i64::MAX);
            {
                let mut g = self.gate();
                for (i, a) in asks.iter().enumerate().filter(|(i, _)| out[*i].is_none()).collect::<Vec<_>>() {
                    match g.turn(a, now) { Turn::Go => go.push(i), Turn::No(e) => out[i] = Some(Err(e)), Turn::Wait(t) if t > end => out[i] = Some(Err(NOT_YET.into())), Turn::Wait(t) => next = next.min(t) }
                }
            }
            if go.is_empty() {
                if next == i64::MAX { break }
                std::thread::sleep(Duration::from_millis((next - now).clamp(1, 1000) as u64));
                continue;
            }
            let mut take = |k: usize, raw: Raw| {
                let Some(&i) = go.get(k).filter(|i| out[**i].is_none()) else { return };
                let used = raw.used;
                // Normally 0.2 s. This line is all that later tells whether a late bar was the exchange's doing (the 11.3 s at midnight of 12-27 was never explained)
                let took = (self.clock)() - now;
                if took > SLOW_MS { eprintln!("slow answer {:.1} s: {}", took as f64 / 1e3, asks[i].key) }
                let (got, r) = match read(raw) { Ok(v) => guard(|| use_it(i, v)).map_or_else(|| (Got::Failed, Err("panic while handling the answer".into())), |(useful, r)| (if useful { Got::Useful } else { Got::Useless }, r)), Err((g, e)) => (g, Err(e)) };
                let (mut g, now) = (self.gate(), (self.clock)());
                g.got(&asks[i], &got, now);
                if let Some(w) = used { g.used(&asks[i].url, w, now) }
                out[i] = Some(r);
            };
            guard(|| (self.send)(&go.iter().map(|i| asks[*i].url.clone()).collect::<Vec<_>>(), &mut take));
            for k in 0..go.len() { take(k, Raw { err: "no answer".into(), ..Default::default() }) }      // an address that gave no answer at all counts for the interval too
        }
        out.into_iter().map(|r| r.unwrap_or_else(|| Err("not asked".into()))).collect()
    }
    pub fn one(&self, a: Ask, wait_ms: i64) -> Res<Value> { self.ask(&[a], wait_ms, |_, v| (!hollow(&v), Ok(v))).pop().unwrap_or_else(|| Err("not asked".into())) }

    /// For keep_ms the received answer is used again. name = what is remembered.
    pub fn keep(&self, name: &str, keep_ms: i64, get: impl FnOnce() -> Res<Value>) -> Res<Value> {
        let kept = || self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let now = (self.clock)();
        if let Some((_, v)) = kept().get(name).filter(|x| x.0 > now) { return Ok(v.clone()) }
        let v = get()?;
        let mut k = kept();
        k.retain(|_, x| x.0 > now);
        k.insert(name.into(), (now + keep_ms, v.clone()));
        Ok(v)
    }

    /// The query functions of at-runtime (book, price, funding, exchange rate) take one bare function to ask with — this door is lent to them meanwhile.
    pub fn lend<T>(self: &Arc<Self>, f: impl FnOnce(Fetch) -> T) -> T {
        HERE.with(|h| *h.borrow_mut() = Some(self.clone()));
        let r = f(|url| {
            let d = HERE.with(|h| h.borrow().clone()).ok_or("no request door")?;
            // an empty funding list is an answer, "no settlement in that span" — an interval for it would reject other spans of the same symbol
            let get = || d.ask(&[Ask { first: true, ..Ask::of(url.into()) }], 3_000, |_, v| (url.contains("funding") || !hollow(&v), Ok(v))).pop().unwrap_or_else(|| Err("not asked".into()));
            if url.contains("/public/instruments") { return d.keep(url, INFO_KEEP_MS, get) }
            get().and_then(|v| if url.contains("/ticker") && hollow(&v) { Err("empty answer for the last price".into()) } else { Ok(v) })
        });
        HERE.with(|h| *h.borrow_mut() = None);
        r
    }
}

/// Does the answer bring nothing: an empty list, an empty `data` from OKX.
fn hollow(v: &Value) -> bool { [v, &v["data"]].iter().any(|v| v.as_array().is_some_and(|a| a.is_empty())) }

/// The body of a refusal is kept (only there does the exchange say what it blocked). OKX gives errors as 200 too, with the reason in `code`.
fn read(r: Raw) -> Result<Value, (Got, String)> {
    let text = || String::from_utf8_lossy(&r.body).chars().filter(|c| !c.is_control()).take(200).collect::<String>();
    if r.status == 0 { return Err((Got::Failed, r.err.clone())) }
    let v: Option<Value> = serde_json::from_slice(&r.body).ok();      // not JSON = an error below (with the body)
    if matches!(r.status, 418 | 429) || v.as_ref().is_some_and(|v| v["code"] == "50011") { let e = format!("HTTP {} {}", r.status, text()); return Err((Got::Limited(r.retry_after, e.clone()), e)) }
    match v { Some(v) if r.status == 200 && !v["code"].as_str().is_some_and(|c| c != "0") => Ok(v), _ => Err((Got::Failed, format!("HTTP {} {}", r.status, text()))) }
}

/// Many addresses in one curl. Addresses go in on stdin. Bodies go to numbered files in a temp folder (on stdout the answers would mix); each finished one is told at once by a line on stderr (stdout is held back until the end).
pub fn curl(urls: &[String], each: &mut dyn FnMut(usize, Raw)) {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("at_door_{}_{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let mut go = || -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        let conf: String = urls.iter().enumerate().map(|(i, u)| format!("url = \"{u}\"\noutput = \"{}\"\n", dir.join(i.to_string()).display())).collect();
        // immediate: without it curl holds the other requests to the same host until the first answer
        // no-progress-meter: curl 7.88 of the operating image mixes the progress of a batch into stderr even with -s, and the lines cannot be read
        // 5 s: normally 0.1–0.3 s. A longer limit would let one hung connection delay the bar-close decisions by that much
        let mut c = std::process::Command::new("curl").args(["-s", "--no-progress-meter", "--parallel", "--parallel-immediate", "--parallel-max", "8", "--compressed", "-m", "5", "--max-filesize", "8388608", "-A", "generic-client", "-w", "%{stderr}%{urlnum}\t%{http_code}\t%header{retry-after}\t%header{x-mbx-used-weight-1m}\t%{errormsg}\n", "-K", "-"])
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).spawn()?;
        if let Some(mut i) = c.stdin.take() { i.write_all(conf.as_bytes())? }
        for l in std::io::BufReader::new(c.stderr.take().ok_or(std::io::ErrorKind::BrokenPipe)?).lines() {
            let l = l?;
            let f: Vec<&str> = l.split('\t').collect();
            let Some(i) = f.first().and_then(|i| i.parse::<usize>().ok()).filter(|i| *i < urls.len()) else { eprintln!("curl: unknown line {l}"); continue };      // ask counts that address as 'no answer'
            let (n, err) = (|k: usize| f.get(k).and_then(|x| x.trim().parse::<f64>().ok()), f.get(4).unwrap_or(&"").to_string());
            // a 200 whose body was cut off counts as not received
            each(i, Raw { status: if err.is_empty() { n(1).unwrap_or(0.0) as u16 } else { 0 }, retry_after: n(2).map(|x| x as i64), used: n(3), body: std::fs::read(dir.join(i.to_string())).unwrap_or_default(), err });      // no file = empty body → read refuses it as not JSON
        }
        c.wait().map(|_| ())      // the lines above tell each address's result (the exit status is that of the last one only)
    };
    if let Err(e) = go() { for i in 0..urls.len() { each(i, Raw { err: format!("curl: {e}"), ..Default::default() }) } }
    let _ = std::fs::remove_dir_all(&dir);      // a temp folder — if it stays, the names still do not clash
}
