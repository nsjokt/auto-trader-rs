//! Are the ledgers written on time · is a substitute model doing the judging — one line for each cycle just passed that has no record. The job runner calls this every 5 minutes and turns a failure (exit 1) into an alert. Run by hand within 60 minutes of the cycle, it is written as a normal judgement (later = missed).
use super::js::J;
use super::{book, cycle_start};
use crate::alerts;
use crate::Res;
use at_data::venue::us as cal;
use at_runtime::replay::{iso_utc, parse_iso};
use std::path::Path;

const GRACE: i64 = 10 * 60_000_000;      // a normal cycle is written within 2–3 minutes
const DAY: i64 = 86_400_000_000;

pub fn late(now: i64, data: &Path) -> Res<Vec<String>> {
    let last = |k: &str| -> Res<Option<String>> { book::lines(&data.join(k).join("judgments.jsonl"))?.last().map(|r| r.str("cycle").map(String::from)).transpose() };
    let (mut out, slot) = (vec![], cycle_start(now - GRACE));
    for (k, arg) in [("live_judge", "coin"), ("live_judge_pos", "pos"), ("live_judge_sns", "sns")] {
        let Some(c) = last(k)? else { out.push(format!("{k}: the ledger has no record at all → at-jobs ledger {arg}")); continue };      // all four ledgers have been written since December — none means the folder is not mounted
        if parse_iso(&c)? < slot { out.push(format!("{k}: no cycle {} UTC (last {}) → at-jobs ledger {arg}", iso_utc(slot)[5..16].replace('T', " "), &c[5..16])) }
    }
    if let Some(c) = last("live_judge_us")? {
        let ran = (now - GRACE - 22 * DAY / 24).div_euclid(DAY) * DAY + 22 * DAY / 24;      // every day 22:00 UTC (07:00 KST)
        let want = cal::iso(cal::last_done(ran / 1000));
        if c < want { out.push(format!("live_judge_us: no cycle {want} (last {c}) → at-jobs ledger us")) }
    } else { out.push("live_judge_us: the ledger has no record at all → at-jobs ledger us".into()) }
    Ok(out)
}
/// Puts the judgements of the four ledgers in order of time and gives how many in a row, from the end, the present model could not answer, and the last reason. Lines without a call (missed) do not count.
pub fn replaced(data: &Path) -> Res<(usize, String)> {
    let mut l = vec![];
    for k in ["live_judge", "live_judge_pos", "live_judge_sns", "live_judge_us"] {
        for r in book::lines(&data.join(k).join("judgments.jsonl"))? {
            if r.some("prompt_sha256").is_none() { continue }
            let why = match r.some("raw") { Some(w) => w.get("fallback_from").and_then(J::s).filter(|f| f.starts_with(super::judge::MODEL)),      // failures of the old model do not count
                None => Some(r.get("error").and_then(J::s).unwrap_or("no reason")) };
            l.push((parse_iso(r.str("at")?)?, why.map(String::from)));
        }
    }
    l.sort();
    let run: Vec<String> = l.into_iter().rev().map_while(|x| x.1).collect();
    Ok((run.len(), run.into_iter().next().unwrap_or_default()))
}
/// Alerts once a day when it is more than six in a row. The day told (UTC) is written to `told`.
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
