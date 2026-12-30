//! 장부가 제때 적히나 · 판단을 대체 모델이 계속하고 있나 — 방금 지난 주기의 기록이 없으면 한 줄씩. 예약 실행기가 5분마다 불러 실패(exit 1)를 알림으로 바꾼다. 주기 +60분 안에 손으로 돌리면 정상 판단으로 적힌다(늦으면 missed).
use super::js::J;
use super::{book, cycle_start};
use crate::alerts;
use crate::Res;
use at_data::venue::us as cal;
use at_runtime::replay::{iso_utc, parse_iso};
use std::path::Path;

const GRACE: i64 = 10 * 60_000_000;      // 정상 주기는 2~3분 안에 적힌다
const DAY: i64 = 86_400_000_000;

pub fn late(now: i64, data: &Path) -> Res<Vec<String>> {
    let last = |k: &str| -> Res<Option<String>> { book::lines(&data.join(k).join("judgments.jsonl"))?.last().map(|r| r.str("cycle").map(String::from)).transpose() };
    let (mut out, slot) = (vec![], cycle_start(now - GRACE));
    for (k, arg) in [("live_judge", "coin"), ("live_judge_pos", "pos"), ("live_judge_sns", "sns")] {
        let Some(c) = last(k)? else { out.push(format!("{k}: the ledger has no record at all → at-jobs ledger {arg}")); continue };      // all four ledgers have been written since December — none means the folder is not mounted
        if parse_iso(&c)? < slot { out.push(format!("{k}: no cycle {} UTC (last {}) → at-jobs ledger {arg}", iso_utc(slot)[5..16].replace('T', " "), &c[5..16])) }
    }
    if let Some(c) = last("live_judge_us")? {
        let ran = (now - GRACE - 22 * DAY / 24).div_euclid(DAY) * DAY + 22 * DAY / 24;      // 매일 22:00 UTC(07:00 KST)
        let want = cal::iso(cal::last_done(ran / 1000));
        if c < want { out.push(format!("live_judge_us: no cycle {want} (last {c}) → at-jobs ledger us")) }
    } else { out.push("live_judge_us: the ledger has no record at all → at-jobs ledger us".into()) }
    Ok(out)
}
/// 네 장부의 판단을 시간순으로 놓고, 끝에서부터 지금 모델이 답하지 못한 것이 몇 번 이어졌나와 마지막 이유. 모델을 부르지 않은 줄(missed)은 세지 않는다.
pub fn replaced(data: &Path) -> Res<(usize, String)> {
    let mut l = vec![];
    for k in ["live_judge", "live_judge_pos", "live_judge_sns", "live_judge_us"] {
        for r in book::lines(&data.join(k).join("judgments.jsonl"))? {
            if r.some("prompt_sha256").is_none() { continue }
            let why = match r.some("raw") { Some(w) => w.get("fallback_from").and_then(J::s).filter(|f| f.starts_with(super::judge::MODEL)),      // 옛 모델이 못 답한 것은 세지 않는다
                None => Some(r.get("error").and_then(J::s).unwrap_or("no reason")) };
            l.push((parse_iso(r.str("at")?)?, why.map(String::from)));
        }
    }
    l.sort();
    let run: Vec<String> = l.into_iter().rev().map_while(|x| x.1).collect();
    Ok((run.len(), run.into_iter().next().unwrap_or_default()))
}
/// 여섯 번 넘게 이어졌으면 하루에 한 번 알린다. 알린 날(UTC)은 told 에 적는다.
pub fn tell_replaced(now: i64, data: &Path, told: &Path, outbox: &Path) -> Res<bool> {
    let ((n, why), day) = (replaced(data)?, iso_utc(now)[..10].to_string());
    if n < 6 || std::fs::read_to_string(told).is_ok_and(|t| t == day) { return Ok(false) }
    alerts::put(outbox, now as f64 / 1e6, "judge_watch", "warning", &format!("Opus gave no answer {n} times in a row, Sonnet answered instead — last reason: {}", super::collect::cut(&why, 300)))?;
    std::fs::write(told, day).map_err(|e| format!("{}: {e}", told.display()))?;
    Ok(true)
}
pub fn run(now: i64, data: &Path) -> Res<String> {
    let bad = late(now, data)?;
    if bad.is_empty() { Ok(format!("{} ok", &iso_utc(now)[..19])) } else { Err(format!("ledger late:\n  {}", bad.join("\n  "))) }
}
