//! Looks at the data before a replay (M102.1 ②) — with broken-off prices of the premium pair, missing 1-minute bars of a perpetual or no listing list, it says which file and which day and stops. A file that is not there at all stops the replay itself.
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
/// Before its listing a coin needs at least this many daily bars on Binance (same rule as the logger).
const MIN_HIST: usize = 180;

/// Replay spec of one strategy for [start, end) (seconds) — an array when there are several engines. now = the present: if the end lies in the future, data up to now is enough.
pub fn replay(cfg: &Value, data: &Path, strategy: &str, start: f64, end: f64, now: f64) -> Res<Value> {
    let all = plans(cfg)?;
    let mine: Vec<&Plan> = all.iter().filter(|p| p.decl.id == strategy).collect();
    let p = mine.first().ok_or_else(|| format!("{strategy}: no engine is switched on (enabled, strategy_weights)"))?;
    let place = match p.st.place { Some(f) => f(p, data, start, end, now)?, None => Place::Replay { fx: 0.0, events: vec![] } };
    let now_us = (now * 1e6) as i64;
    let w = World { cfg, data, place: &place, now_us };
    let mut v = mine.into_iter().map(|p| w.spec(p)).collect::<Res<Vec<_>>>()?;
    if v.iter().any(|v| !v["window"].is_null() && v["market"] != "US") {      // the window of US stocks can only be "exits only", and the replay does not look at it (equity.rs) — while it is wound down the settlement still runs the strategy as it is
        return Err(format!("{strategy}: config start_date, end_date or drain_only — a replay does not know the strategy's period (it would count trades outside it)")) }
    Ok(if v.len() == 1 { v.remove(0) } else { v.into() })
}

/// One day of 1-minute bars of a perpetual: first and last minute (seconds), number of minutes, volume.
pub struct Day { pub first: i64, pub upto: i64, pub n: i64, pub vol: f64 }
/// Table of the 1-minute bars by day (days since 1970-01-01) + the last minute.
pub struct Days { pub by: BTreeMap<i64, Day>, pub last: i64 }
/// (start of the minute in seconds, volume) → table by day. Of equal minutes the first row. None without rows.
pub fn by_day(mut rows: Vec<(i64, f64)>) -> Option<Days> {
    rows.sort_by_key(|r| r.0);
    rows.dedup_by_key(|r| r.0);
    let mut d = Days { by: BTreeMap::new(), last: rows.last()?.0 };
    for (t, v) in rows {
        let x = d.by.entry(t.div_euclid(DAY)).or_insert(Day { first: t, upto: t, n: 0, vol: 0.0 });
        (x.upto, x.n, x.vol) = (t, x.n + 1, x.vol + v.max(0.0));               // an empty cell (NaN) counts as 0 — one empty minute does not make it a day without trading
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

/// Are there enough daily bars before the listing day (a new coin with a short history is not for this strategy).
pub fn seasoned(data: &Path, coin: &str, d0: i64) -> Res<bool> { Ok(read_candles(&data.join(format!("ohlcv/{coin}USDT_1d.parquet")))?.iter().filter(|b| b.t < (d0 * DAY) as f64).count() >= MIN_HIST) }
/// Is this a listing the replay counts — the side that fetches the data (at-jobs replaydata) also uses this to know what has to be there.
pub fn enterable(data: &Path, coin: &str, d0: i64) -> Res<bool> { Ok(seasoned(data, coin, d0)? && perp_listed(data, coin, d0, perp_days(data, coin)?.as_ref())?) }

/// Could the Binance perpetual be entered at midnight after d0 (the time of entry). By the 1-minute bars of that day → old daily bars → the present list of symbols.
pub fn perp_listed(data: &Path, coin: &str, d0: i64, m: Option<&Days>) -> Res<bool> {
    // there must be trading from the first minute after midnight: a delisted perpetual leaves rows with a frozen price and volume 0, and one listed later in the day had no market at midnight
    if let Some(d) = m.and_then(|m| m.by.get(&(d0 + 1))) { return Ok(d.first == (d0 + 1) * DAY && d.vol > 0.0) }
    let f = data.join(format!("futures/{coin}USDT_1d_fut.parquet"));
    if f.exists() {
        let t = read_cols(&f, &["open_time"])?.remove(0).i()?;
        if t.iter().any(|t| { let x = t.div_euclid(1_000_000_000); (d0 - 3) * DAY <= x && x <= (d0 + 3) * DAY }) { return Ok(true) }
    }
    let f = data.join("futures/perp_listing.json");
    let list = read_json(&f)?;
    if list.as_object().is_none_or(|m| m.is_empty()) { return Err(format!("{}: the listing record is empty", f.display())) }
    Ok(list[format!("{coin}USDT")]["onboard_ms"].as_i64().is_some_and(|ms| ms <= (d0 + 1) * DAY * 1000))      // not in the list = never listed, or delisted
}

// ── listing logger CSV (moved out of an engine file, M107.1 — the data jobs read it too) ──
/// A chunk of CSV → rows (handles commas, line breaks and "" inside quotes).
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

/// detect rows → (coin in capitals, d0). Dropped when it does not look like a date (parse_detect_events).
pub fn detects(text: &str) -> Vec<(String, String)> {
    let mut rows = csv(text).into_iter();
    let Some(head) = rows.next() else { return vec![] };
    let at = |k: &str| head.iter().position(|h| h == k);
    let (Some(k), Some(c), Some(d)) = (at("kind"), at("coin"), at("d0")) else { return vec![] };
    rows.filter(|r| r.len() == head.len() && r[k] == "detect" && day(&r[d]).is_some()).map(|r| (r[c].to_uppercase(), r[d].clone())).collect()
}

/// The file of listings → detect rows. An error when it cannot be read or has another header — read as "no new listing", a missed entry would go unnoticed.
#[cfg(private)]      // only the private strategies use it (M107.2)
pub(crate) fn events(p: &Path) -> Res<Vec<(String, String)>> {
    let t = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let head = csv(t.lines().next().unwrap_or("")).pop().unwrap_or_default();
    if ["kind", "coin", "d0"].iter().any(|k| !head.iter().any(|h| h == k)) { return Err(format!("{}: the header lacks kind, coin or d0", p.display())) }
    Ok(detects(&t))
}

/// "YYYY-MM-DD" → days since 1970-01-01.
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
