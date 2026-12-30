//! 재생 전에 자료를 본다(M102.1 ②) — 끊긴 김프 시세·빠진 무기한 1분봉·없는 상장 목록이면 어느 파일·어느 날인지 말하고 멈춘다. 파일이 아예 없는 것은 재생이 스스로 멈춘다.
//! A replay keeps using the last value once a path ends, so unless stopped here it makes P&L from a fake premium or a frozen price (12-02: a listing replay −0.31% against +22% real, 12-23 Upbit ALGO).
use crate::spec::{plans, read_json, Place, Plan, World, DAY_US};
use at_runtime::data::{read_candles, read_cols};
use at_runtime::replay::{parse_iso, Res};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(crate) const DAY: i64 = 86_400;
/// The private replay checks (premium legs, listing minute bars) moved to src/private (M107.2); their old paths stay.
#[cfg(private)]
pub use crate::private::{gap, whole};
/// 상장 전 바이낸스 일봉이 이만큼은 있어야 한다(로거와 같은 규칙).
const MIN_HIST: usize = 180;

/// 한 전략의 [start, end)(초) 재생 명세 — 엔진이 여럿이면 배열. now = 지금: 재생 끝이 앞날이면 지금까지의 자료만 있으면 된다.
pub fn replay(cfg: &Value, data: &Path, strategy: &str, start: f64, end: f64, now: f64) -> Res<Value> {
    let all = plans(cfg)?;
    let mine: Vec<&Plan> = all.iter().filter(|p| p.decl.id == strategy).collect();
    let p = mine.first().ok_or_else(|| format!("{strategy}: no engine is switched on (enabled, strategy_weights)"))?;
    let place = match p.st.place { Some(f) => f(p, data, start, end, now)?, None => Place::Replay { fx: 0.0, events: vec![] } };
    let now_us = (now * 1e6) as i64;
    let w = World { cfg, data, place: &place, now_us };
    let mut v = mine.into_iter().map(|p| w.spec(p)).collect::<Res<Vec<_>>>()?;
    if v.iter().any(|v| !v["window"].is_null() && v["market"] != "US") {      // 미국 주식의 window 는 '청산만' 뿐이고 재생은 그것을 안 본다(equity.rs) — 접는 동안에도 결산은 전략 그대로
        return Err(format!("{strategy}: config start_date, end_date or drain_only — a replay does not know the strategy's period (it would count trades outside it)")) }
    Ok(if v.len() == 1 { v.remove(0) } else { v.into() })
}

/// 하루치 무기한 1분봉: 첫 분·마지막 분(초)·분 수·거래량.
pub struct Day { pub first: i64, pub upto: i64, pub n: i64, pub vol: f64 }
/// 1분봉의 날별 표(날 = 1970-01-01 부터) + 마지막 분.
pub struct Days { pub by: BTreeMap<i64, Day>, pub last: i64 }
/// (분의 시작 초, 거래량) → 날별 표. 같은 분은 앞 줄. 줄이 없으면 None.
pub fn by_day(mut rows: Vec<(i64, f64)>) -> Option<Days> {
    rows.sort_by_key(|r| r.0);
    rows.dedup_by_key(|r| r.0);
    let mut d = Days { by: BTreeMap::new(), last: rows.last()?.0 };
    for (t, v) in rows {
        let x = d.by.entry(t.div_euclid(DAY)).or_insert(Day { first: t, upto: t, n: 0, vol: 0.0 });
        (x.upto, x.n, x.vol) = (t, x.n + 1, x.vol + v.max(0.0));               // 빈 칸(NaN)은 0 으로 — 한 분이 비었다고 그날이 '거래 없음'이 되지 않게
    }
    Some(d)
}
pub fn minute_files(data: &Path, coin: &str) -> Vec<PathBuf> { ["m73", "lev1m"].iter().map(|x| data.join(format!("{x}/k1m_{coin}USDT.parquet"))).collect() }
pub(crate) fn perp_days(data: &Path, coin: &str) -> Res<Option<Days>> {
    let mut rows = vec![];
    for f in minute_files(data, coin).iter().filter(|f| f.exists()) {
        let mut c = read_cols(f, &["open_time", "volume"])?.into_iter();
        let (t, v) = (c.next().unwrap().i()?, c.next().unwrap().f()?);
        rows.extend(t.into_iter().map(|t| t.div_euclid(1_000_000_000)).zip(v));
    }
    Ok(by_day(rows))
}

/// 상장일 앞 일봉이 충분한가(이력 짧은 새 코인은 이 전략의 대상이 아니다).
pub fn seasoned(data: &Path, coin: &str, d0: i64) -> Res<bool> { Ok(read_candles(&data.join(format!("ohlcv/{coin}USDT_1d.parquet")))?.iter().filter(|b| b.t < (d0 * DAY) as f64).count() >= MIN_HIST) }
/// 재생이 세는 상장인가 — 자료를 받는 쪽(at-jobs replaydata)도 이 판정으로 무엇이 꼭 있어야 하는지 정한다.
pub fn enterable(data: &Path, coin: &str, d0: i64) -> Res<bool> { Ok(seasoned(data, coin, d0)? && perp_listed(data, coin, d0, perp_days(data, coin)?.as_ref())?) }

/// d0 다음 날 자정(진입 시각)에 바이낸스 무기한에 들어갈 수 있었나. 그날의 1분봉 → 과거 일봉 → 지금의 상장 목록 순.
pub fn perp_listed(data: &Path, coin: &str, d0: i64, m: Option<&Days>) -> Res<bool> {
    // 자정 첫 분부터 거래가 있어야 한다: 폐지된 무기한은 가격이 멈춘 거래량 0 줄이 남고, 낮에 상장된 날은 자정에 시장이 없었다
    if let Some(d) = m.and_then(|m| m.by.get(&(d0 + 1))) { return Ok(d.first == (d0 + 1) * DAY && d.vol > 0.0) }
    let f = data.join(format!("futures/{coin}USDT_1d_fut.parquet"));
    if f.exists() {
        let t = read_cols(&f, &["open_time"])?.remove(0).i()?;
        if t.iter().any(|t| { let x = t.div_euclid(1_000_000_000); (d0 - 3) * DAY <= x && x <= (d0 + 3) * DAY }) { return Ok(true) }
    }
    let f = data.join("futures/perp_listing.json");
    let list = read_json(&f)?;
    if list.as_object().is_none_or(|m| m.is_empty()) { return Err(format!("{}: the listing record is empty", f.display())) }
    Ok(list[format!("{coin}USDT")]["onboard_ms"].as_i64().is_some_and(|ms| ms <= (d0 + 1) * DAY * 1000))      // 목록에 없음 = 상장된 적 없거나 폐지
}

// ── listing logger CSV (moved out of an engine file, M107.1 — the data jobs read it too) ──
/// CSV 한 덩어리 → 행(따옴표 안의 쉼표·줄바꿈·"" 지원).
pub(crate) fn csv(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell, mut quoted) = (vec![], vec![], String::new(), false);
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => { it.next(); cell.push('"') }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\n' if !quoted => { row.push(std::mem::take(&mut cell)); rows.push(std::mem::take(&mut row)) }
            '\r' if !quoted => {}
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() { row.push(cell); rows.push(row) }
    rows
}

/// detect 행 → (코인 대문자, d0). 날짜 모양이 아니면 버린다(parse_detect_events).
pub fn detects(text: &str) -> Vec<(String, String)> {
    let mut rows = csv(text).into_iter();
    let Some(head) = rows.next() else { return vec![] };
    let at = |k: &str| head.iter().position(|h| h == k);
    let (Some(k), Some(c), Some(d)) = (at("kind"), at("coin"), at("d0")) else { return vec![] };
    rows.filter(|r| r.len() == head.len() && r[k] == "detect" && day(&r[d]).is_some()).map(|r| (r[c].to_uppercase(), r[d].clone())).collect()
}

/// 상장 기록 파일 → detect 행. 못 읽거나 머리줄이 다르면 오류 — '새 상장 없음'으로 읽으면 진입을 놓치고도 모른다.
#[cfg(private)]      // only the private strategies use it (M107.2)
pub(crate) fn events(p: &Path) -> Res<Vec<(String, String)>> {
    let t = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let head = csv(t.lines().next().unwrap_or("")).pop().unwrap_or_default();
    if ["kind", "coin", "d0"].iter().any(|k| !head.iter().any(|h| h == k)) { return Err(format!("{}: the header lacks kind, coin or d0", p.display())) }
    Ok(detects(&t))
}

/// "YYYY-MM-DD" → 1970-01-01 부터의 날 수.
pub(crate) fn day(s: &str) -> Option<i64> { if s.len() != 10 { return None } parse_iso(&format!("{s}T00:00:00")).ok().map(|us| us.div_euclid(DAY_US)) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_reads_the_logger_csv() {
        let t = "logged_at,kind,coin,d0,title\nx,skip,A,2026-01-01,t\nx,detect,bank,2026-01-02,\"Bank(BANK), \"\"new\"\" notice\"\r\nx,detect,B,2026-1-3,t\nx,detect,C\nx,detect,D,2026-01-04,t";
        assert_eq!(detects(t), [("BANK".to_string(), "2026-01-02".to_string()), ("D".into(), "2026-01-04".into())]);
        assert!(detects("").is_empty() && detects("a,b\n1,2\n").is_empty());
    }
}
