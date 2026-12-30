//! 현재가·호가·체결·펀딩·환율과 차트가 지나가며 묻는 봉. 현재가는 거래소마다 전체를 1초에 한 번 받아 두고(종목 수와 상관없이 요청 하나), 나머지는 부를 때만 묻는다.
use crate::{calendar::DAY_MS, collect::{lock, Svc}, door::Ask, venue::{self, Place}};
use at_runtime::{data::{read_daily, Res}, direct};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// 이보다 오래전에 받은 값은 주지 않는다(service.PRICE_MAX_AGE_MS)
const MAX_AGE_MS: i64 = 10_000;
/// 찾을 때만 받는 거래소(prices_on_request)는 마지막으로 찾은 지 이만큼 지나면 그만 받는다
const IDLE_MS: i64 = 3_600_000;
/// 전체 현재가가 절반 넘게 줄어든 답은 이만큼 믿지 않는다 — 계속 그러면 정말 준 것이다
const SHRUNK_MS: i64 = 3_600_000;
/// 이보다 오래된 일봉 환율은 쓰지 않는다
const FX_FILE_DAYS: i64 = 10;
const FX_KEEP_MS: i64 = 300_000;
const PASS_KEEP_MS: i64 = 10_000;
/// 모든 출처가 실패했을 때의 값(core/fx_provider). 엔진은 이 값으로 판단하지 않는다(quotes.rs svc_fx).
const FX_LAST: f64 = 1400.0;
const FX_API: &str = "https://api.exchangerate-api.com/v4/latest/USD";

#[derive(Default)]
pub(crate) struct Prices { got: HashMap<Place, (i64, HashMap<String, (f64, i64)>)>, stat: HashMap<Place, (usize, usize, String)>, asked: HashMap<Place, i64>, fx_told: bool }

/// 못 주는 까닭: 없는 종목(404 — 부르는 쪽은 거래소에 직접 묻지 않는다) · 지금 못 받음(502)
#[derive(Debug, PartialEq)]
pub enum No { Rejected(String), Upstream(String) }

impl Svc {
    pub fn poll_prices(&self) {
        let now = self.now();
        let asked = |p: Place| lock(&self.px).asked.get(&p).is_some_and(|t| now - t < IDLE_MS);
        let (places, asks): (Vec<_>, Vec<Ask>) = Place::ALL.iter().filter_map(|p| Some((*p, p.exchange()?))).filter(|(p, x)| !x.prices_on_request() || asked(*p))
            .filter_map(|(p, x)| { let (url, read) = x.prices()?; Some(((p, read), Ask { first: true, ..Ask::of(url) })) }).filter(|x| self.door.free(&x.1)).unzip();
        let r = self.door.ask(&asks, 0, |i, v| {
            let (p, read) = places[i];
            let m = read(&v);
            let (n, t, mut px) = (m.len(), self.now(), lock(&self.px));
            let was = px.got.get(&p).filter(|x| t - x.0 < SHRUNK_MS).map_or(0, |x| x.1.len());
            if n == 0 { return (false, Err(format!("현재가 모양 이상 {}", v.to_string().chars().take(120).collect::<String>()))) }
            if n * 2 < was { return (false, Err(format!("현재가 답이 짧음: {was}종목이던 것이 {n}종목"))) }      // 받아들이면 빠진 종목이 '없는 종목'(404)이 되어 봇이 거래소에 직접 묻지도 않는다
            px.got.insert(p, (t, m));
            (true, Ok(()))
        });
        let mut px = lock(&self.px);
        for ((p, _), r) in places.iter().zip(r) { let s = px.stat.entry(*p).or_default(); match r { Ok(()) => s.0 += 1, Err(e) => { s.1 += 1; s.2 = e } } }
    }
    pub fn run_prices(self: &Arc<Self>, every: Duration) {
        self.every("현재가 받기", every, |s| s.poll_prices());
    }

    fn market<'a>(&self, id: &'a str) -> Result<(Place, &'a str), No> { venue::parse_id(id).filter(|x| x.0.exchange().is_some_and(|e| e.prices().is_some())).ok_or_else(|| No::Rejected("현재가·호가를 주지 않는 종목(바이낸스·OKX 무기한·업비트 원화만)".into())) }

    /// (값, 받은 길). 받아 둔 것이 10초 안이면 그것, 아니면 한 종목만 묻는다.
    pub fn price(self: &Arc<Self>, id: &str) -> Result<(f64, &'static str), No> {
        let (p, base) = self.market(id)?;
        let now = self.now();
        {
            let mut px = lock(&self.px);
            px.asked.insert(p, now);
            if let Some((_, m)) = px.got.get(&p).filter(|x| now - x.0 <= MAX_AGE_MS) { return m.get(&p.symbol(base)).map(|x| (x.0, "all")).ok_or_else(|| No::Rejected(format!("{} 에 {} 없음", p.door(), p.symbol(base)))) }
        }
        self.door.lend(|get| direct::price(get, id)).map(|x| (x, "rest")).map_err(No::Upstream)
    }
    /// 최근에 받은 값들 — 등록된 종목만.
    pub fn prices(&self) -> Value {
        let ids: std::collections::BTreeSet<String> = self.status().as_array().into_iter().flatten().filter_map(|x| Some(x["inst_id"].as_str()?.to_string())).collect();
        let px = lock(&self.px);
        let one = |id: &String| { let (p, b) = venue::parse_id(id)?; let (recv, m) = px.got.get(&p)?; let x = m.get(&p.symbol(b))?; Some((id.clone(), json!({"px": x.0, "ts": x.1, "recv": recv}))) };
        json!({"prices": ids.iter().filter_map(one).collect::<serde_json::Map<_, _>>(), "watch": px.stat.iter().map(|(p, s)| (p.door().to_string(), json!({"n": s.0, "errors": s.1, "last_error": s.2}))).collect::<serde_json::Map<_, _>>()})
    }

    /// 지금 호가 20단계 [[가격, 코인 수], …](기억하지 않음)
    pub fn book(self: &Arc<Self>, id: &str, depth: usize) -> Result<Value, No> {
        self.market(id)?;
        let (b, a) = self.door.lend(|get| direct::book(get, id)).map_err(No::Upstream)?;
        let side = |l: Vec<at_core::fill::Level>| l.iter().take(depth).map(|x| json!([x.price, x.size])).collect::<Vec<_>>();
        Ok(json!({"bids": side(b), "asks": side(a)}))
    }
    pub fn trades(&self, id: &str, n: i64) -> Result<Value, No> {
        let (p, base) = self.market(id)?;
        let (url, read) = p.exchange().and_then(|x| x.trades(base, n)).ok_or_else(|| No::Rejected("체결을 주지 않는 거래소".into()))?;
        let lot = self.contracts(p, base).map_err(No::Upstream)?.ok_or_else(|| No::Rejected(format!("{} 에 {} 없음", p.door(), p.symbol(base))))?;
        let v = self.door.one(Ask::of(url), 3_000).map_err(No::Upstream)?;
        let t = read(&v, lot).ok_or_else(|| No::Upstream("체결 모양 이상".into()))?;
        Ok(json!({"trades": t.iter().map(|x| json!([x.0, x.1, x.2, if x.3 { "buy" } else { "sell" }])).collect::<Vec<_>>()}))
    }
    /// 무기한 펀딩 정산 이력. 다 못 받으면 오류 — 일부만으로 정산하지 않는다.
    pub fn funding(self: &Arc<Self>, id: &str, start: i64, end: i64) -> Result<Value, No> {
        let e = self.door.lend(|get| direct::funding(get, id, start, end)).map_err(No::Upstream)?;
        Ok(json!({"events": e}))
    }

    /// 달러/원: 네이버 → exchangerate-api → 일봉 파일 → 1400(source = constant). 5분 동안 같은 값.
    pub fn fx(self: &Arc<Self>) -> Value {
        let got = self.door.keep("fx", FX_KEEP_MS, || {
            let ok = |r: &f64| direct::won(*r);
            let live = self.door.lend(direct::fx).map(|r| (r, "naver")).or_else(|e| { eprintln!("환율 네이버 실패: {e}"); self.door.one(Ask { first: true, ..Ask::of(FX_API.into()) }, 3_000).and_then(|v| v["rates"]["KRW"].as_f64().filter(ok).map(|r| (r, "exchangerate-api")).ok_or_else(|| "환율 모양 이상".into())) });
            match live { Ok((r, s)) => { lock(&self.px).fx_told = false; return Ok(json!({"rate": r, "source": s})) } Err(e) => eprintln!("환율 둘째 출처 실패: {e}") }
            let file = self.cfg.fx.as_ref().and_then(|p| read_daily(p).map_err(|e| eprintln!("환율 일봉 파일: {e}")).ok()).and_then(|v| v.last().copied()).filter(|x| ok(&x.1) && self.now().div_euclid(DAY_MS) - x.0 <= FX_FILE_DAYS);
            let (rate, source, why) = match file { Some((d, r)) => (r, "parquet", format!("{} 일봉 {r:.2} 사용", crate::calendar::iso(d))), None => (FX_LAST, "constant", format!("일봉 파일도 없거나 낡음 → {FX_LAST} 고정값(엔진은 판단하지 않는다)")) };
            if !std::mem::replace(&mut lock(&self.px).fx_told, true) { self.send(&[format!("[marketdata] 달러/원 환율 출처가 모두 실패 — {why}")]) }
            Ok(json!({"rate": rate, "source": source}))
        });
        got.unwrap_or(Value::Null)      // 위에서 늘 값을 준다
    }

    /// 저장도 등록도 하지 않는 차트용 봉(시각순 [ms, 시, 고, 저, 종, 거래량], 마지막은 안 끝난 봉일 수 있다). 거래소가 한 번에 주는 것보다 많으면 과거로 이어 받는다.
    pub fn pass_bars(&self, p: Place, base: &str, tf: &str, limit: i64, before: Option<i64>) -> Res<Value> {
        self.door.keep(&format!("pass {p:?} {base} {tf} {limit} {before:?}"), PASS_KEEP_MS, || {
            let x = p.exchange().ok_or_else(|| venue::no_tf(p.door(), tf))?;
            let (mut out, mut to) = (vec![], before);
            while (out.len() as i64) < limit {
                let n = (limit - out.len() as i64).min(x.page());
                let a = Ask::of(venue::chart_url(p, base, tf, to, n)?);
                let v = match self.door.one(Ask { key: format!("pass {}", a.key), ..a }, 5_000) { Ok(v) => v, Err(e) if !out.is_empty() => { eprintln!("{base} {tf} 차트의 과거 쪽을 못 받음: {e}"); break } Err(e) => return Err(e) };      // 과거 쪽을 못 받으면 받은 데까지
                let mut rows = x.read_bars(&v, true, 0)?;
                rows.retain(|r| to.is_none_or(|t| r.open_time < t));
                let Some(first) = rows.first() else { break };
                let short = (rows.len() as i64) < n;
                to = Some(first.open_time);
                rows.append(&mut out);
                out = rows;
                if short { break }
            }
            Ok(json!({"candles": out.iter().map(|r| json!([r.open_time, r.open, r.high, r.low, r.close, r.base_vol])).collect::<Vec<_>>()}))
        })
    }
    pub fn pass_day(&self, p: Place, base: &str) -> Res<Value> {
        self.door.keep(&format!("day {p:?} {base}"), PASS_KEEP_MS, || {
            let (url, read) = p.exchange().and_then(|x| x.day(base)).ok_or("하루 변동을 주지 않는 거래소")?;
            read(&self.door.one(Ask::of(url), 5_000)?).map(|(px, pct)| json!({"price": px, "chg_pct": pct})).ok_or_else(|| "하루 변동 모양 이상".into())
        })
    }
}
