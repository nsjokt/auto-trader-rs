//! 운영 전략 칸 — 판단은 at_engines 재생 그대로(명세 → 조립 → 실행). 설정 사본에서 종목·주기만 칸의 값으로 바꾼다.
use crate::data::No;
use at_engines::registry::{find, strategies, Feed};
use at_engines::{build_replay, inputs};
use at_ops::settle::feed::minute_end;
use at_runtime::replay::{iso_naive, Driver};
use serde_json::{json, Value};
use std::path::Path;

/// 재생할 준비가 된 칸. cap = 엔진들에 배정된 자본의 합, span = 봉·펀딩·1분봉이 다 있는 구간(초).
pub struct Plan { pub specs: Vec<Value>, pub cap: f64, pub span: (f64, f64), pub print: Vec<String> }

pub fn known(id: &str) -> bool { find(id).is_some() }

/// 칸 하나를 본다. now = 지금(초).
pub fn plan(cfg: &Value, data: &Path, id: &str, (venue, market, bases, tf): (&str, &str, &[&str], &str), now: f64) -> Result<Plan, No> {
    let st = find(id).ok_or_else(|| No::Bad(format!("{id}: 모르는 전략")))?;
    let d = &st.decl;
    if d.legs.len() > 1 { return Err(No::NotFor("두 거래소를 맞잡는 전략 — 칸으로 나눌 수 없다".into())) }
    let (_, v, m) = d.legs[0];
    if (v, m) != (venue, market) { return Err(No::NotFor(format!("운영 엔진은 {v}/{m} 만 한다"))) }
    if d.aux() || st.feed.is_some_and(Feed::listings) { return Err(No::NotFor("종목이 칸이 아니라 공지·주식 목록에서 정해진다".into())) }
    if st.feed == Some(Feed::Perp) && data.join("m73").exists() { return Err(No::NotFor("재생이 data/m73(아직 열지 않은 2026 표본)을 읽는다 — m73 없는 자료 폴더로만".into())) }
    let mut cfg = cfg.clone();
    for d in strategies().iter().map(|s| &s.decl) { if d.id != id && cfg[d.id].is_object() { cfg[d.id]["enabled"] = json!(false) } }      // 다른 전략의 1분봉 끝에 매이지 않게
    cfg[id]["enabled"] = json!(true);
    (cfg[id][st.coins], cfg[id]["interval"]) = (json!(bases), json!(tf));
    for k in bases.iter().map(|b| format!("{id}_{}", b.to_lowercase())).filter(|_| st.per_coin) { if cfg["strategy_weights"][&k].as_f64().unwrap_or(0.0) == 0.0 { cfg["strategy_weights"][k] = json!(0.1) } }      // 비중을 안 준 종목 = 10%(옛 행렬과 같음)
    // 없는 파일만 '데이터 없음', 나머지는 실패 — 어느 쪽도 통과로 세지 않는다
    let no = |e: String| if e.contains("(os error 2)") { No::Missing(e) } else { No::Bad(e) };
    let specs = match inputs::replay(&cfg, data, id, 0.0, now, now).map_err(no)? { Value::Array(v) => v, one => vec![one] };
    let (engines, cx) = build_replay(&specs, data).map_err(no)?;
    let (mut a, mut z, mut print) = (f64::MIN, now, vec![]);
    for s in engines.iter().flat_map(|e| e.series()).filter(|s| bases.contains(&s.base.as_str())) {
        if s.tf != tf { return Err(No::NotFor(format!("엔진이 {} 봉으로만 판단한다", s.tf))) }
        let (key, st) = (format!("{}/{}/{}/{}", s.venue, s.market, s.base, s.tf), cx.stores.get(&(s.id.clone(), s.tf.clone())));
        let bars = st.map_or(vec![], |b| b.candles((now * 1000.0) as i64, 1_000_000));
        let (Some(x), Some(y)) = (bars.first(), bars.last()) else { return Err(No::Missing(format!("시세 저장소에 {key} 봉이 없음"))) };
        a = a.max(x.t_ms as f64 / 1000.0);
        z = z.min(y.t_ms as f64 / 1000.0 + st.map_or(0.0, |b| b.step as f64 / 1000.0));
        let text = format!("시세 저장소 {key} {}봉 마지막 {}", bars.len(), iso_naive(y.t_ms * 1000));
        if !print.contains(&text) { print.push(text) }
    }
    for f in cx.funding.values() { z = z.min(f.last().map_or(0.0, |x| (x.0 / 3_600_000 + 8) as f64 * 3600.0)) }
    if let Some(m) = minute_end(data, &cfg).map_err(no)? { z = z.min(m as f64 / 1e6); print.push(format!("1분봉 끝 {}", iso_naive(m))) }
    let cap = specs.iter().map(|s| s["seed_usd"].as_f64()).sum::<Option<f64>>().ok_or_else(|| No::Bad("명세에 시작 자본이 없음".into()))?;
    Ok(Plan { specs, cap, span: (a, z), print })
}

/// [start, end) 재생 → (원장 거래 행, 끝에 아직 들고 있는 보유 수). half = 편측 스프레드.
pub fn run(p: &Plan, data: &Path, half: f64, start: f64, end: f64) -> Result<(Vec<Value>, usize), String> {
    let mut specs = p.specs.clone();
    for s in &mut specs { s["half_spread"] = json!(half) }
    let (mut engines, mut cx) = build_replay(&specs, data)?;
    Driver::new(specs[0]["close_delay"].as_f64().ok_or("명세에 close_delay 없음")?).run(&mut engines, &mut cx, start, end)?;
    let gaps = cx.funding_gaps.borrow();
    if !gaps.is_empty() { return Err(format!("펀딩 자료가 보유 구간을 덮지 못함(그 뒤가 0 으로 계산됨): {:?}", gaps.keys())) }
    if let Some(b) = &cx.broken { return Err(format!("재생이 도중에 깨짐: {b}")) }
    drop(gaps);
    Ok((cx.trades, engines.iter().map(|e| e.open_rows().len()).sum()))
}
