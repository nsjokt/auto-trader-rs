//! 시세 서비스의 주소들 — 답 모양은 core/marketdata/service.py make_app 과 같다. 읽는 쪽: rust/at-runtime/src/quotes.rs · core/marketdata/client.py · dashboard/board.py.
//! 하나 더: GET /pass?venue=binance|binance_perp|okx|okx_perp|upbit&kind=klines|ticker24&symbol=<코인>&tf=&limit=&before_ms= — 저장도 등록도 하지 않는 조회(차트용).
use crate::{collect::{Key, Svc}, httpd::{Req, Resp}, price::No, query, venue::{by_chart_name, chart_names, has_tf, parse_id}};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

/// 요청 본문은 받지 않지만(승인도 주소 줄로 온다) 있으면 읽고 버린다
pub const BODY_CAP: usize = 64 << 10;

fn refuse(e: No) -> Resp { let (code, what, why) = match e { No::Rejected(w) => (404, "REJECTED", w), No::Upstream(w) => (502, "UPSTREAM", w) }; Resp::json(code, &json!({"error": what, "reason": why})) }
fn send(r: Result<Value, No>) -> Resp { r.map_or_else(refuse, |v| Resp::json(200, &v)) }

/// 숫자 칸: 없으면 None, 있는데 숫자가 아니거나 범위 밖이면 오류
fn int(r: &Req, name: &str, lo: i64, hi: i64) -> Result<Option<i64>, Resp> {
    r.arg(name).map(|x| x.parse().ok().filter(|n| (lo..=hi).contains(n)).ok_or_else(|| Resp::error(422, &format!("{name} is from {lo} to {hi}")))).transpose()
}
fn need(r: &Req, name: &str) -> Result<String, Resp> { r.arg(name).filter(|x| !x.is_empty()).map(String::from).ok_or_else(|| Resp::error(422, &format!("{name} is needed"))) }

pub fn handle(s: &Arc<Svc>, r: &Req) -> Resp { route(s, r).unwrap_or_else(|e| e) }

fn route(s: &Arc<Svc>, r: &Req) -> Result<Resp, Resp> {
    const T: i64 = 4_102_444_800_000;      // 2100년 — 그 밖의 값은 달력 계산이 넘친다
    let known = ["/health", "/status", "/venues", "/prices", "/fx", "/price", "/book", "/trades", "/funding", "/bars", "/pass", "/approve"];
    if !known.contains(&r.path.as_str()) { return Err(Resp::error(404, "no such address")) }
    if r.method != if r.path == "/approve" { "POST" } else { "GET" } { return Err(Resp::error(405, "a method this address does not take")) }
    let series = || -> Result<Key, Resp> { Ok((need(r, "inst_id")?, need(r, "tf")?)) };
    Ok(match r.path.as_str() {
        // 수집 고리가 1분 넘게 안 돌면 500 — 프로세스는 살아 있어 도커가 달리 알 길이 없다
        "/health" => { let ok = s.idle() <= 60_000; Resp::json(if ok { 200 } else { 500 }, &json!({"ok": ok, "series": s.count()})) }
        "/status" => Resp::json(200, &s.status()),
        "/venues" => Resp::json(200, &s.venues()),
        "/prices" => Resp::json(200, &s.prices()),
        "/fx" => Resp::json(200, &s.fx()),
        "/price" => send(s.price(&need(r, "inst_id")?).map(|(px, from)| json!({"px": px, "source": from}))),
        "/book" => { let d = int(r, "depth", 1, 100)?.unwrap_or(20); send(s.book(&need(r, "inst_id")?, d as usize)) }
        "/trades" => { let n = int(r, "n", 1, 200)?.unwrap_or(100); send(s.trades(&need(r, "inst_id")?, n)) }
        "/funding" => {
            let (id, a, b) = (need(r, "inst_id")?, int(r, "start", 0, T)?, int(r, "end", 0, T)?);
            match (parse_id(&id).filter(|x| x.0.folder().1 == "perp"), a, b) { (Some(_), Some(a), Some(b)) if a <= b => send(s.funding(&id, a, b)), _ => Resp::json(400, &json!({"error": "BAD_REQUEST", "reason": "needs a perpetual symbol and start ≤ end"})) }
        }
        "/bars" => {
            let k = series()?;
            let mut ask = query::Ask { n: int(r, "n", 1, 20_000)?, start: int(r, "start", 0, T)?, end: int(r, "end", 0, T)?, since: int(r, "since", 0, T)? };
            if ask.n.is_none() && ask.since.is_none() && ask.start.is_none() { ask.n = Some(500) }
            let (want, wait) = (int(r, "wait_for", 0, T)?, r.arg("wait_s").map_or(Some(0.0), |x| x.parse::<f64>().ok()).filter(|w| (0.0..=5.0).contains(w)).ok_or_else(|| Resp::error(422, "wait_s is from 0 to 5"))?);
            let adjust = Some(r.arg("adjust").unwrap_or("none")).filter(|a| ["none", "split", "split_dividend"].contains(a)).ok_or_else(|| Resp::error(422, "adjust is none, split or split_dividend"))?;
            match s.ensure(&k.0, &k.1) {
                Err(why) => return Err(Resp::json(404, &json!({"error": "REJECTED", "inst_id": k.0, "tf": k.1, "reason": why}))),
                // 막 등록해 받는 중 = 봉 없음 + 빈 칸(엔진은 새로 들어가지 않는다)
                Ok(false) => return Ok(Resp::json(200, &json!({"inst_id": k.0, "tf": k.1, "bars": [], "columns": crate::collect::COLUMNS, "status": "pending", "gaps": [[null, null, "BACKFILLING"]], "last_closed": null, "lag_s": null, "flags": 0, "gate_version": crate::gate::GATE_VERSION}))),
                Ok(true) => {}
            }
            if let Some(t) = want { s.wait_for(&k, t, Duration::from_secs_f64(wait)) }
            s.bars(&k, ask, adjust).map_or_else(|e| Resp::error(500, &e), |v| Resp::json(200, &v))
        }
        "/pass" => {
            let p = by_chart_name(&need(r, "venue")?).ok_or_else(|| Resp::error(422, &format!("venue is one of {}", chart_names())))?;
            let sym = need(r, "symbol")?;
            if sym.len() > 20 || !sym.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) { return Err(Resp::error(422, "symbol is 1 to 20 capital letters and digits (the coin)")) }
            let got = match r.arg("kind") {
                Some("klines") => {
                    let tf = need(r, "tf")?;
                    if !has_tf(p, &tf) { return Err(Resp::error(422, &format!("this exchange does not give {tf} bars"))) }
                    s.pass_bars(p, &sym, &tf, int(r, "limit", 1, 1000)?.unwrap_or(500), int(r, "before_ms", 1, T)?)
                }
                Some("ticker24") => s.pass_day(p, &sym),
                _ => return Err(Resp::error(422, "kind is klines or ticker24")),
            };
            send(got.map_err(No::Upstream))
        }
        _ => {
            let (k, t, why) = (series()?, int(r, "open_time", 1, T - 1)?.ok_or_else(|| Resp::error(422, "open_time is needed"))?, need(r, "reason")?);
            if why.chars().count() < 3 { return Err(Resp::error(422, "reason takes at least 3 characters")) }
            match s.approve(&k, t, &why) { Ok(Some(v)) => Resp::json(200, &v), Ok(None) => Resp::json(404, &json!({"error": "UNSUBSCRIBED", "inst_id": k.0, "tf": k.1})), Err(e) => Resp::error(400, &e) }
        }
    })
}
