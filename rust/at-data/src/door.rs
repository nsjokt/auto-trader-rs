//! 바깥으로 나가는 요청은 모두 이 문 하나를 지난다 — 되풀이된 사고(12-18 빈 답을 초당 5회, 12-23 늦은 일봉을 2초마다 1,000개씩, 12-24 격리한 봉 2,000개를 0.5초마다)는 모두 "다시 묻는 간격" 을 길마다 따로 막은 데서 났다.
//! 문이 지키는 것: ① 거래소 한도의 share 만 쓴다 ② 429·418 이면 그 거래소 전체를 쉰다 ③ 소용없는 답을 준 질문은 1·2·4…60초 간격으로만 다시 나간다. curl 을 부르는 곳도 여기뿐이다.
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
/// 야후는 늘 전 기간(0.5~0.9MB)을 받는다 — 거래소가 갑자기 쉰 날 1분마다 다시 받지 않게 길게(옛 주식 엔진도 10분)
const YAHOO_MAX_S: i64 = 600;
/// 방금 닫힌 봉을 엔진이 기다리는 동안(마감 + 30초)은 2초마다 다시 묻는다
const FRESH_MS: i64 = 30_000;
const URGENT_MS: i64 = 20_000;

/// 바깥에 물을 것 하나. key = 같은 질문인지(거래소+주소+종목+주기), bar = (기다리는 봉이 닫힌 시각, 봉 길이) — 봉 수집만, first = 먼저 나갈 것(현재가·호가처럼 엔진이 기다리는 것. 방금 닫힌 봉은 저절로 먼저다).
#[derive(Clone, Debug)]
pub struct Ask { pub key: String, pub url: String, pub bar: Option<(i64, i64)>, pub first: bool }
impl Ask {
    pub fn of(url: String) -> Self {
        let (path, args) = url.split_once('?').unwrap_or((&url, ""));
        let who: Vec<&str> = args.split('&').filter(|a| matches!(a.split('=').next(), Some("symbol" | "symbols" | "interval" | "instId" | "bar" | "instType" | "markets" | "market"))).collect();
        Ask { key: format!("{path}?{}", who.join("&")), bar: None, first: false, url }
    }
}

/// 주소의 값: 거래소(쉬는 단위), 한도를 나눠 쓰는 묶음, 창 길이, 창 안 한도, 이 요청의 무게.
struct Toll { venue: &'static str, lane: String, window_ms: i64, cap: f64, weight: f64 }

/// 거래소 문서의 한도(2026-12-26 확인): 바이낸스 = IP 마다 분당 무게(선물 2,400·현물 6,000), OKX = 주소마다 2초당 횟수. 모르는 주소는 나가지 못한다 — 무게를 적어야 쓸 수 있다.
fn toll(url: &str) -> Res<Toll> {
    let no = || format!("an address the request door does not know: {}", url.split('?').next().unwrap_or(""));
    let (host, path) = url.strip_prefix("https://").and_then(|u| u.split_once('/')).ok_or_else(no)?;
    let (path, args) = path.split_once('?').unwrap_or((path, ""));
    let arg = |k: &str| args.split('&').find_map(|a| a.strip_prefix(k)?.strip_prefix('='));
    let limit: u32 = arg("limit").and_then(|x| x.parse().ok()).unwrap_or(500);
    let one = arg("symbol").is_some();
    let t = |venue, lane: &str, window_ms, cap, weight| Ok(Toll { venue, lane: lane.into(), window_ms, cap, weight });
    if !args.chars().all(|c| c.is_ascii_alphanumeric() || "-_.=&%,".contains(c)) { return Err(no()) }      // 주소는 curl 설정 줄에 그대로 들어간다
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
        ("api.upbit.com", p) => t("upbit", match p {      // 조회 묶음마다 초당 10회(IP)
            "v1/ticker" | "v1/ticker/all" => "upbit/ticker",
            "v1/orderbook" => "upbit/orderbook",
            _ if p.starts_with("v1/candles/") => "upbit/candle",
            _ => return Err(no()),
        }, 1_000, 10.0, 1.0),
        // 공개된 한도가 없는 곳 — 우리가 정한 값(분당)
        ("query1.finance.yahoo.com", p) if p.starts_with("v8/finance/chart/") => t("yahoo", "yahoo", 60_000, 60.0, 1.0),
        // the check of the daily close: a rest of its own, so that a refusal there does not take the exchange rate away. Two a minute leave (10 × share 0.4 × half)
        ("api.stock.naver.com", p) if p.starts_with("chart/domestic/item/") && p.ends_with("/minute") => t("naver_minute", "naver_minute", 60_000, 10.0, 1.0),
        ("api.stock.naver.com", "marketindex/exchange/FX_USDKRW") => t("naver", "naver", 60_000, 30.0, 1.0),
        ("api.exchangerate-api.com", "v4/latest/USD") => t("exchangerate", "exchangerate", 60_000, 10.0, 1.0),
        _ => Err(no()),
    }
}

/// 답을 받아 본 결과. useful = 새로 얻은 것이 있나(빈 답·관문이 격리함·저장된 것 0 = false).
#[derive(Clone, Debug, PartialEq)]
pub enum Got { Useful, Useless, Failed, Limited(Option<i64>, String) }
#[derive(Debug, PartialEq)]
pub enum Turn { Go, Wait(i64), No(String) }

/// 한 시간 치 요청 수(분마다)와 거래소가 답 머리말로 알려 준 이 IP 의 분당 무게(다른 프로그램이 쓴 것까지)
#[derive(Default)]
struct Tally { mins: VecDeque<(i64, u64)>, used: Option<(i64, f64)> }

#[derive(Default)]
struct Again { bar: Option<i64>, wait_s: i64, next: i64 }

/// 판정만 하는 부분(시계·통신 없음). share = 거래소 한도 가운데 우리가 쓰는 몫.
pub struct Gate { share: f64, used: BTreeMap<String, VecDeque<(i64, f64)>>, rest: BTreeMap<&'static str, (i64, String)>, again: HashMap<String, Again>, tally: BTreeMap<&'static str, Tally> }
impl Gate {
    pub fn new(share: f64) -> Self { Gate { share, used: Default::default(), rest: Default::default(), again: Default::default(), tally: Default::default() } }

    /// 지금 나가도 되나. Go 면 나간 것으로 센다.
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
    /// 물어보기만 한다(세지 않음).
    pub fn look(&mut self, a: &Ask, now: i64) -> Turn {
        let t = match toll(&a.url) { Ok(t) => t, Err(e) => return Turn::No(e) };
        if let Some((until, why)) = self.rest.get(t.venue).filter(|r| r.0 > now) { return Turn::No(format!("{} resting ({} s left): {why}", t.venue, (until - now) / 1000 + 1)) }
        if let Some(x) = self.again.get(&a.key).filter(|x| x.next > now && x.bar == a.bar.map(|b| b.0)) { return Turn::No(format!("the same question again in {} s", (x.next - now) / 1000 + 1)) }
        let q = self.used.entry(t.lane).or_default();
        while q.front().is_some_and(|x| x.0 <= now - t.window_ms) { q.pop_front(); }
        // 보통 요청은 우리 몫의 절반까지만: 봉이 닫힌 순간 백필이 창을 다 채워 두었으면 엔진이 기다리는 봉이 1분 밀린다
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
                if x.bar != bar { *x = Again { bar, ..Default::default() } }      // 새 봉은 새 질문이다 — 앞 봉 때 벌어진 간격을 잇지 않는다
                x.wait_s = (x.wait_s * 2).clamp(1, if a.url.contains("yahoo") { YAHOO_MAX_S } else { BACKOFF_MAX_S });
                if let (Got::Useless, Some(c)) = (g, bar) { if now - c < FRESH_MS { x.wait_s = x.wait_s.min(2) } }
                x.next = now + x.wait_s * 1000;
                if let Some((_, step)) = a.bar { x.next = x.next.min(((now - GRACE_MS).div_euclid(step) + 1) * step + GRACE_MS) }      // 다음 봉 마감을 넘겨 기다리지 않는다
            }
        }
        if self.again.len() > 5_000 { self.again.retain(|_, x| x.next > now) }
    }

    pub fn used(&mut self, url: &str, weight: f64, now: i64) { if let Ok(t) = toll(url) { self.tally.entry(t.venue).or_default().used = Some((now, weight)) } }

    /// 거래소마다: 최근 1분에 쓴 무게(OKX 는 요청 수)와 우리 상한, 요청 수, 쉬는 중이면 언제까지·왜.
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

/// 받은 그대로. status 0 = 연결 실패(err 에 까닭). used = 답 머리말의 분당 무게(바이낸스).
#[derive(Clone, Debug, Default)]
pub struct Raw { pub status: u16, pub retry_after: Option<i64>, pub used: Option<f64>, pub body: Vec<u8>, pub err: String }
/// 여러 주소를 한꺼번에 묻고, 답이 오는 대로 하나씩 넘긴다(느린 하나가 나머지 봉의 저장을 막지 않게).
pub type Send_ = Box<dyn Fn(&[String], &mut dyn FnMut(usize, Raw)) + Send + Sync>;
pub struct Door { gate: Mutex<Gate>, send: Send_, pub clock: fn() -> i64, kept: Mutex<HashMap<String, (i64, Value)>> }

/// Not even asked (no failure)
pub(crate) const NOT_YET: &str = "no turn for this request yet (our own limit)";
/// 패닉을 여기서 멈춘다. None = 패닉(까닭은 Rust 가 표준 오류에 이미 적었다) — 부르는 쪽이 실패로 센다.
pub(crate) fn guard<T>(f: impl FnOnce() -> T) -> Option<T> { std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok() }

thread_local! { static HERE: RefCell<Option<Arc<Door>>> = const { RefCell::new(None) } }
/// 계약 크기 같은 종목 정보는 하루에 몇 번도 안 바뀐다
const INFO_KEEP_MS: i64 = 3_600_000;

impl Door {
    pub fn new(share: f64, send: Send_, clock: fn() -> i64) -> Self { Door { gate: Mutex::new(Gate::new(share)), send, clock, kept: Default::default() } }
    fn gate(&self) -> MutexGuard<'_, Gate> { self.gate.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn status(&self) -> BTreeMap<&'static str, Value> { self.gate().status((self.clock)()) }
    /// 지금 물으면 바로 나가나.
    pub fn free(&self, a: &Ask) -> bool { self.gate().look(a, (self.clock)()) == Turn::Go }

    /// 묻고, 답을 use_it 에 넘긴다(패닉하면 실패로 센다 — 그대로 올라가면 간격이 안 붙어 같은 질문이 0.2초마다 나간다). use_it 은 (소용 있었나, 결과) 를 돌려준다 — 문이 다음 간격을 그것으로 정하므로 빼먹을 수 없다. wait_ms = 차례를 기다리는 한도.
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
                // 보통 0.2초. 늦은 봉이 거래소 탓인지 뒤에서 알 수 있는 것은 이 줄뿐이다(12-27 자정의 11.3초는 까닭을 못 찾았다)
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

    /// keep_ms 동안은 받은 답을 다시 쓴다. name = 무엇을 기억하나.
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

    /// at-runtime 의 조회 함수(호가·현재가·펀딩·환율)는 맨 함수 하나를 받아 주소를 묻는다 — 그동안 이 문을 빌려준다.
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

/// 얻은 것이 없는 답인가: 빈 목록, OKX 의 빈 data.
fn hollow(v: &Value) -> bool { [v, &v["data"]].iter().any(|v| v.as_array().is_some_and(|a| a.is_empty())) }

/// 거절 본문을 버리지 않는다(거래소가 무엇을 막았는지는 본문에만 있다). OKX 는 오류도 200 으로 주고 code 에 적는다.
fn read(r: Raw) -> Result<Value, (Got, String)> {
    let text = || String::from_utf8_lossy(&r.body).chars().filter(|c| !c.is_control()).take(200).collect::<String>();
    if r.status == 0 { return Err((Got::Failed, r.err.clone())) }
    let v: Option<Value> = serde_json::from_slice(&r.body).ok();      // JSON 이 아님 = 아래에서 오류(본문을 함께 적는다)
    if matches!(r.status, 418 | 429) || v.as_ref().is_some_and(|v| v["code"] == "50011") { let e = format!("HTTP {} {}", r.status, text()); return Err((Got::Limited(r.retry_after, e.clone()), e)) }
    match v { Some(v) if r.status == 200 && !v["code"].as_str().is_some_and(|c| c != "0") => Ok(v), _ => Err((Got::Failed, format!("HTTP {} {}", r.status, text()))) }
}

/// curl 한 번에 여러 주소. 주소는 표준 입력으로 준다. 본문은 임시 폴더의 번호 파일로(여러 답이 표준 출력에서 섞인다), 끝난 것은 표준 오류로 한 줄씩 바로 온다(표준 출력은 끝날 때까지 모아 둔다).
pub fn curl(urls: &[String], each: &mut dyn FnMut(usize, Raw)) {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("at_door_{}_{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let mut go = || -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        let conf: String = urls.iter().enumerate().map(|(i, u)| format!("url = \"{u}\"\noutput = \"{}\"\n", dir.join(i.to_string()).display())).collect();
        // immediate: 없으면 curl 이 같은 곳으로 가는 나머지를 첫 답이 올 때까지 붙들어 둔다
        // no-progress-meter: 운영 이미지의 curl 7.88 은 -s 를 줘도 묶음 요청의 진행 표시를 표준 오류에 섞어 줄을 못 읽게 한다
        // 5초: 보통 0.1~0.3초. 길면 멈춘 연결 하나가 봉 마감 판단을 그만큼 늦춘다
        let mut c = std::process::Command::new("curl").args(["-s", "--no-progress-meter", "--parallel", "--parallel-immediate", "--parallel-max", "8", "--compressed", "-m", "5", "--max-filesize", "8388608", "-A", "generic-client", "-w", "%{stderr}%{urlnum}\t%{http_code}\t%header{retry-after}\t%header{x-mbx-used-weight-1m}\t%{errormsg}\n", "-K", "-"])
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).spawn()?;
        if let Some(mut i) = c.stdin.take() { i.write_all(conf.as_bytes())? }
        for l in std::io::BufReader::new(c.stderr.take().ok_or(std::io::ErrorKind::BrokenPipe)?).lines() {
            let l = l?;
            let f: Vec<&str> = l.split('\t').collect();
            let Some(i) = f.first().and_then(|i| i.parse::<usize>().ok()).filter(|i| *i < urls.len()) else { eprintln!("curl: unknown line {l}"); continue };      // ask counts that address as 'no answer'
            let (n, err) = (|k: usize| f.get(k).and_then(|x| x.trim().parse::<f64>().ok()), f.get(4).unwrap_or(&"").to_string());
            // 200 을 받고 본문이 끊긴 답은 받지 못한 것
            each(i, Raw { status: if err.is_empty() { n(1).unwrap_or(0.0) as u16 } else { 0 }, retry_after: n(2).map(|x| x as i64), used: n(3), body: std::fs::read(dir.join(i.to_string())).unwrap_or_default(), err });      // 파일이 없음 = 본문이 빔 → read 가 JSON 아님으로 거절한다
        }
        c.wait().map(|_| ())      // 주소마다의 성패는 위의 줄로 안다(끝 상태는 마지막 하나의 것)
    };
    if let Err(e) = go() { for i in 0..urls.len() { each(i, Raw { err: format!("curl: {e}"), ..Default::default() }) } }
    let _ = std::fs::remove_dir_all(&dir);      // 임시 폴더 — 남아도 이름이 겹치지 않는다
}
