//! The gate of the store — same criteria as the old Python gate. Only bars that pass here get into the store.
use crate::store::{Row, Series};

pub const GATE_VERSION: u16 = 1;
pub const OUTLIER_WARN: u32 = 1;
const WARN_PCT: f64 = 0.30;
const QUARANTINE_PCT: f64 = 0.80;

#[derive(Debug, Default)]
pub struct Verdict { pub bad: Vec<String>, pub jumps: Vec<i64>, pub warn: Vec<i64> }

/// What is wrong with the values themselves. px = open, high, low, close.
pub(crate) fn malformed(px: [f64; 4], vol: f64) -> Option<&'static str> {
    let [open, high, low, close] = px;
    if px.iter().any(|x| !x.is_finite()) || !vol.is_finite() { return Some("empty value") }
    if px.iter().any(|x| *x <= 0.0) { return Some("price of 0 or less") }
    if low > open.min(close) + 1e-12 || high < open.max(close) - 1e-12 { return Some("high and low out of line") }
    (vol < 0.0).then_some("negative volume")
}
/// What is wrong with the form of one bar (nothing = None). now_ms = exchange time.
pub(crate) fn defect(s: &Series, r: &Row, now_ms: i64) -> Option<&'static str> {
    if let Some(d) = malformed([r.open, r.high, r.low, r.close], r.base_vol) { return Some(d) }
    match s.closed_at(r.open_time) { None => Some("not the start of a bar"), Some(c) if c > now_ms => Some("not closed yet"), _ => None }
}

/// rows = by time, stored and new bars only (a refused value among them would become the reference for the next bar). Only fresh ones (to be stored now) are judged: the close is compared with the bar before and, if the bar after is already stored (a hole being filled), with that one too. seen = the values to look for jumps in (stocks = with splits taken out, others = same as rows).
pub fn check(s: &Series, rows: &[Row], seen: &[Row], fresh: &dyn Fn(i64) -> bool, now_ms: i64) -> Verdict {
    let mut v = Verdict::default();
    for (i, r) in rows.iter().enumerate().filter(|(_, r)| fresh(r.open_time)) {
        if let Some(d) = defect(s, r, now_ms) { v.bad.push(format!("{} {d}", at_core::fill::py_naive_str(r.open_time * 1000))); continue }
        let gap = |a: usize| (seen[a + 1].close / seen[a].close - 1.0).abs();
        let mut mv = if i > 0 { gap(i - 1) } else { 0.0 };
        if rows.get(i + 1).is_some_and(|n| !fresh(n.open_time)) { mv = mv.max(gap(i)) }
        if mv > QUARANTINE_PCT { v.jumps.push(r.open_time) }
        if mv > WARN_PCT { v.warn.push(r.open_time) }
    }
    v
}
