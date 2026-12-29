//! 운영 화면의 판정: 읽어 온 값 → 항목 {key, section, label, level, detail, at}. 문턱과 말은 여기 한 곳에 있다.
use super::comma;
use at_runtime::{data::Res, replay::parse_iso};
use serde_json::{json, Value};

const DAY: f64 = 86_400.0;
const SECTIONS: [&str; 10] = ["봇", "로그", "잡", "지갑", "증거금", "대조", "엔진", "관찰 엔진", "김프", "시세"];

fn it(key: &str, section: &str, label: &str, level: &str, detail: String) -> Value { json!({"key": key, "section": section, "label": label, "level": level, "detail": detail, "at": null}) }
/// 판정 코드 → 화면의 말. 모르는 것은 글자 그대로.
fn ko(s: &Value) -> &str {
    match s.as_str().unwrap_or("") { "OK" | "ok" => "정상", "STALE" | "stale" => "늦음", "UNKNOWN" => "모름(기록 부족)", "NOT_MONITORABLE" => "감시 대상 아님", "failed" => "실패", "partial" => "일부 실패", "missed" => "놓침", "duplicate" => "중복",
        "active" => "가동", "off" => "꺼짐", "none" => "없음", "bad" => "불일치", "error" => "오류", s => s }
}
fn hours_ago(d: &Value) -> String { d["age_h"].as_f64().map_or(String::new(), |a| format!(" · {a:.1}시간 전")) }
fn list(v: &Value) -> impl Iterator<Item = &Value> { v.as_array().into_iter().flatten() }
fn table(v: &Value) -> impl Iterator<Item = (&String, &Value)> { v.as_object().into_iter().flatten() }
fn joined<'a>(l: impl Iterator<Item = &'a Value>) -> String { l.filter_map(Value::as_str).collect::<Vec<_>>().join(", ") }

/// 빨강 → 노랑 → 초록 → 회색, 같은 색은 섹션 차례.
pub fn sorted(mut v: Vec<Value>) -> Vec<Value> {
    let at = |l: &[&str], x: &Value| l.iter().position(|s| x == s).unwrap_or(l.len());
    v.sort_by_key(|i| (at(&["red", "yellow", "green", "gray"], &i["level"]), at(&SECTIONS, &i["section"])));
    v
}

pub fn bot(h: &Value) -> Vec<Value> {
    let b = &h["processes"]["bot"];
    let mut d = vec![b["age_s"].as_f64().map_or("상태 파일 없음".into(), |a| format!("{a}초 전"))];
    if let Some(c) = h["capital"].as_f64() { d.push(format!("자본 ${}", comma(c, 0))) }
    let issues = joined(list(&b["issues"]));
    let good = b["alive"] == true && issues.is_empty();
    if !issues.is_empty() { d.push(issues) }
    let n = h["errors_24h_count"].as_u64().unwrap_or(0);
    let err = match h["errors_error"].as_str() { Some(e) => ("yellow", format!("{n}줄 · {e}")), None => (if n > 0 { "yellow" } else { "green" }, format!("{n}줄(최대 10줄 표시)")) };
    vec![it("bot", "봇", "알림 · 계좌 감시", if good { "green" } else { "red" }, d.join(" · ")), it("errors_24h", "로그", "최근 에러 줄", err.0, err.1)]
}

/// 미관리 포지션 · 작업들.
pub fn fresh(f: &Value) -> Vec<Value> {
    let bad = joined(list(&f["unmanaged"]["bad"]));
    let (level, detail) = if let Some(e) = f["unmanaged"]["error"].as_str() { ("yellow", format!("확인 불가 — {e}")) } else if bad.is_empty() { ("green", format!("전부 관리됨({} 엔진)", f["unmanaged"]["n"])) } else { ("red", bad) };
    let mut out = vec![it("unmanaged", "봇", "미관리 포지션(청산 미감시)", level, detail)];
    let d = &f["basiswatch"];
    out.push(it("basiswatch", "잡", "basis 감시", match d["status"].as_str() { Some("STALE") => "yellow", Some("OK") => "green", _ => "gray" }, ko(&d["status"]).to_string() + &hours_ago(d)));
    out.extend(table(&f["jobs"]).map(|(n, j)| it(&format!("job:{n}"), "잡", n, match j["status"].as_str() { Some("STALE") => "red", Some("OK") => "green", _ => "gray" }, ko(&j["status"]).to_string() + &hours_ago(j))));
    out
}

pub fn wallets(w: &Value, now: f64) -> Vec<Value> {
    let l = w["wallets"].as_array().filter(|l| !l.is_empty());
    let Some((l, at)) = l.zip(w["at"].as_f64()) else { return vec![it("wallets", "지갑", "지갑 파일", "yellow", if w["available"] == true { "지갑 목록이나 갱신 시각이 없음".into() } else { w["error"].as_str().unwrap_or("없음").into() })] };
    let mut out = if now - at > 7200.0 { vec![it("wallets", "지갑", "지갑 파일", "yellow", format!("마지막 갱신 {:.1}시간 전", (now - at) / 3600.0))] } else { vec![] };
    out.extend(l.iter().map(|w| {
        let key = w["key"].as_str().unwrap_or("?");
        let who = match joined(list(&w["engines"])) { s if s.is_empty() => key.to_string(), s => s };
        let label = match key.split_once(':') { Some((v, _)) => format!("{who} ({})", v.trim_start_matches("paper_")), None => who };
        let (Some(have), Some(need), Some(top)) = (w["have_usd"].as_f64(), w["need_usd"].as_f64(), w["topup_usd"].as_f64()) else { return it(&format!("wallet:{key}"), "지갑", &label, "yellow", "금액을 못 읽음".into()) };
        let more = if top != 0.0 { format!(" · 보충 ${}", comma(top, 2)) } else { String::new() };
        it(&format!("wallet:{key}"), "지갑", &label, if have < need || top > 0.0 { "red" } else { "green" }, format!("보유 ${} / 필요 ${}{more}", comma(have, 2), comma(need, 2)))
    }));
    out
}

/// 엔진 하나 = 대조 줄과 가동 줄. why = 정지 사유.
pub fn engine(name: &str, label: &str, status: &str, badge: &str, why: Option<&str>) -> [Value; 2] {
    let paused = status == "paused";
    [it(&format!("parity:{name}"), "대조", label, match badge { "bad" => "red", "stale" | "error" => "yellow", _ => "green" }, format!("대조 {}", ko(&json!(badge)))),
     it(&format!("engine:{name}"), "엔진", label, if paused { "yellow" } else { "green" }, if paused { format!("정지 — {}", why.filter(|w| !w.is_empty()).unwrap_or("사유 없음")) } else { ko(&json!(status)).into() })]
}

/// 판단 장부의 마지막 판단. 미국 주식은 날짜(그날의 장)만 적힌다.
pub fn judge(name: &str, last: Option<&Value>, now: f64) -> Value {
    let (label, stale) = match name { "live_judge" => ("LLM 판단(코인)", 5.0 * 3600.0), "live_judge_us" => ("LLM 판단(미국 주식)", 4.0 * DAY), "live_judge_pos" => ("LLM 판단(코인·보유 정보)", 5.0 * 3600.0), _ => ("LLM 판단(코인·Bluesky)", 5.0 * 3600.0) };
    let key = format!("judge:{name}");
    let Some((c, st)) = last.and_then(|j| Some((j["cycle"].as_str()?, &j["status"]))) else { return it(&key, "관찰 엔진", label, "gray", "기록 없음".into()) };
    let day = c.len() <= 10;
    let Ok(t) = parse_iso(&if day { format!("{c}T00:00:00") } else { c.into() }).map(|us| us as f64 / 1e6) else { return it(&key, "관찰 엔진", label, "yellow", format!("판단 시각을 못 읽음: {c}")) };
    let when = if day { format!("{c} 미국 세션") } else { let k = crate::ctx::stamp(t + 9.0 * 3600.0); format!("{}/{} {} KST", &k[5..7], &k[8..10], &k[11..16]) };
    let mut i = it(&key, "관찰 엔진", label, if now - t > stale || *st == "failed" { "yellow" } else { "green" }, format!("마지막 판단 {when} · {}", ko(st)));
    i["at"] = json!(c);
    i
}

/// (종목별 김프 — 못 구했으면 까닭, 환율이 지난 일봉 값인가)
pub fn kimp(l: &Res<(Vec<(String, Res<f64>)>, bool)>) -> Value {
    let (level, detail) = match l { Ok((l, old)) => (if *old || l.iter().any(|x| x.1.is_err()) { "yellow" } else { "green" }, l.iter().map(|(c, k)| match k { Ok(k) => format!("{c} {:+.2}%", k * 100.0), Err(e) => format!("{c} 못 구함({e})") }).collect::<Vec<_>>().join(" · ") + if *old { " · 환율이 지난 일봉 값(실시간 출처 실패)" } else { "" }), Err(e) => ("yellow", format!("조회 실패 — {e}")) };
    it("kimp", "김프", "김프 현재값", level, detail)
}

/// 데스크가 1분마다 쓰는 기록(data/exec_timing.json): 메모리 여유와 저하 엔진.
pub fn timing(t: &Value, now: f64) -> Vec<Value> {
    if let Some(e) = t["error"].as_str().filter(|_| t["available"] != true) { return vec![it("exec_timing", "엔진", "메모리 · 저하 기록", "yellow", e.into())] }
    if t["available"] != true { return vec![it("exec_timing", "엔진", "메모리 · 저하 기록", "gray", "기록 파일 없음".into())] }
    if t["updated"].as_f64().is_none_or(|u| now - u > 300.0) { return vec![it("exec_timing", "엔진", "메모리 · 저하 기록", "yellow", "기록이 멈춤(5분 넘게 그대로)".into())] }
    let mut out = vec![];
    if let (Some(a), Some(all)) = (t["mem"]["available_mb"].as_f64(), t["mem"]["total_mb"].as_f64().filter(|x| *x > 0.0)) {
        let free = a / all;      // 바닥나면 컨테이너가 강제로 꺼진다
        out.push(it("mem", "봇", "메모리 여유", if free < 0.07 { "red" } else if free < 0.15 { "yellow" } else { "green" }, format!("{} / {} MB ({:.0}%)", comma(a, 0), comma(all, 0), free * 100.0)));
    } else { out.push(it("mem", "봇", "메모리 여유", "yellow", "못 잼".into())) }
    if !t["degraded"].is_object() { out.push(it("degraded", "엔진", "엔진 저하", "yellow", "확인 불가".into())); return out }
    let bad: Vec<Value> = table(&t["degraded"]).map(|(n, d)| { let mut i = it(&format!("degraded:{n}"), "엔진", &format!("엔진 저하 {n}"), "yellow", d["reason"].as_str().unwrap_or("").into()); i["at"] = json!(d["since"].as_f64().map(|t| crate::ctx::stamp(t) + "Z")); i }).collect();
    out.extend(if bad.is_empty() { vec![it("degraded", "엔진", "엔진 저하", "green", "없음".into())] } else { bad });
    out
}

/// 시세 서비스의 /status·/venues → 요약. 운영 엔진의 봉·호가·현재가가 전부 여기서 온다.
pub fn feed(rows: &Value, venues: &Value) -> Res<Value> {
    let rows = rows.as_array().filter(|_| venues.is_object()).ok_or("시세 서비스: 모르는 답")?;
    if rows.is_empty() { return Err("시세 서비스: 모으는 봉이 하나도 없음".into()) }
    // 칸이 빠진 줄을 0 으로 세면 막힌 봉이 초록이 된다
    if let Some(r) = rows.iter().find(|r| !r["stale"].is_boolean() || ["conflicts", "rejected", "errors_run"].iter().any(|k| !r[*k].is_i64())) { return Err(format!("시세 서비스: {} 줄에 빠진 칸이 있음", r["inst_id"].as_str().unwrap_or("?"))) }
    let sum = |k: &str| rows.iter().filter_map(|r| r[k].as_i64()).sum::<i64>();
    let stale: Vec<String> = rows.iter().filter(|r| r["stale"] == true).map(|r| format!("{} {}", r["inst_id"].as_str().unwrap_or("?"), r["tf"].as_str().unwrap_or("?"))).collect();
    let paused: Vec<&String> = table(venues).filter(|v| !matches!(v.1["paused"], Value::Null | Value::Bool(false))).map(|v| v.0).collect();
    let failing = rows.iter().filter(|r| r["errors_run"].as_i64() >= Some(3)).count();
    Ok(json!({"ok": stale.is_empty() && paused.is_empty() && failing == 0, "series": rows.len(), "stale": stale, "paused": paused, "conflicts": sum("conflicts"), "rejected": sum("rejected"), "errors_run": failing}))
}
pub fn marketdata(m: &Value) -> Value {
    if m["series"].is_null() { return it("marketdata", "시세", "시세 서비스", "red", format!("응답 없음 — {}", m["reason"].as_str().unwrap_or("?"))) }
    let mut d = format!("{}시리즈 · 저장한 봉과 다른 값이 다시 옴 {}번(저장 안 함) · 거부 {}", m["series"], m["conflicts"], m["rejected"]);
    let (stale, paused) = (list(&m["stale"]).count(), joined(list(&m["paused"])));
    if stale > 0 { d += &format!(" · 지연 {stale}") }
    if !paused.is_empty() { d += &format!(" · 시계 중단 {paused}") }
    if m["errors_run"] != 0 { d += &format!(" · 연속 실패 {}", m["errors_run"]) }
    it("marketdata", "시세", "시세 서비스", if m["ok"] == true && m["conflicts"] == 0 && m["rejected"] == 0 { "green" } else { "yellow" }, d)
}

/// 증거금 감시(1분마다 쓰는 파일). 5분 넘게 멈춤·판정 불가·청산까지 30% 미만 = 빨강.
pub fn margin(m: &Value) -> Value {
    if m["available"] != true { return it("margin", "증거금", "증거금 감시", "yellow", m["error"].as_str().unwrap_or("상태 파일 없음").into()) }
    if !m["venues"].is_object() { return it("margin", "증거금", "증거금 감시", "red", "상태 파일에 지갑 표가 없음".into()) }
    let age = m["age_s"].as_f64().unwrap_or(f64::INFINITY);
    if age > 300.0 { return it("margin", "증거금", "증거금 감시", "red", if age.is_finite() { format!("감시 정지 — {age:.0}초 전 (데스크 확인)") } else { "감시한 시각을 못 읽음 (데스크 확인)".into() }) }
    let (mut bad, mut near): (Vec<&str>, Vec<(f64, String)>) = (vec![], vec![]);
    for (n, v) in table(&m["venues"]) {
        let n = n.trim_start_matches("paper_futures_");
        if v["ok"] != true || list(&v["positions"]).any(|p| p["liq_distance_pct"].as_f64().is_none()) { bad.push(n); continue }
        if let Some(d) = list(&v["positions"]).filter_map(|p| p["liq_distance_pct"].as_f64()).min_by(f64::total_cmp) { near.push((d, format!("{n} {:.2}x·청산까지 {d:.0}%", v["effective_leverage"].as_f64().unwrap_or(0.0)))) }
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let red = !bad.is_empty() || near.first().is_some_and(|x| x.0 < 30.0);
    let far = if near.is_empty() { "보유 포지션 없음".into() } else { near.iter().map(|x| &x.1[..]).collect::<Vec<_>>().join(" | ") };
    it("margin", "증거금", "증거금(청산까지 거리)", if red { "red" } else { "green" }, if bad.is_empty() { far } else { format!("판정 불가: {} · {far}", bad.join(", ")) })
}

// ── 신선도 ──
/// 산출물의 나이(시간) → 판정. up = 켜진 지 몇 시간 — 막 켜진 기계에서는 아직 안 돈 것이 정상이다.
pub fn verdict(age: Option<f64>, limit: f64, up: Option<f64>) -> &'static str {
    match age { Some(a) if up.is_none_or(|u| u >= limit) => if a > limit { "STALE" } else { "OK" }, _ => "UNKNOWN" }
}
