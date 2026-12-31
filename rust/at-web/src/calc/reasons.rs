//! Were the numbers written in a judgement's reason in the input of that cycle? Profit is not looked at.
//! Input = the snapshot + the holdings shown in the prompt. A number not there as it is may be one that can be computed from that coin's bars. If not even that, it is a 'number without a source'.
use serde_json::{Map, Value};
use std::collections::HashMap;

const FRAME: [f64; 9] = [1.0, 2.0, 3.0, 4.0, 7.0, 12.0, 24.0, 30.0, 72.0];      // numbers used to name bar intervals, holding times and stop widths
const UNITS: [f64; 5] = [1.0, 0.01, 1e3, 1e6, 1e9];                               // as it is · % · k · M · B
const LEVELS: [f64; 3] = [0.02, 0.03, 0.05];                                      // stop, take-profit and trail widths of the exit rules

fn digits(b: &[u8], i: usize) -> usize { b[i.min(b.len())..].iter().take_while(|c| c.is_ascii_digit()).count() }

/// The numbers in a text (with leading sign and $, thousands commas, decimals, exponent). A number stuck to a word (sma20) is not one.
fn written(s: &str) -> Vec<&str> {
    let (b, mut i, mut out) = (s.as_bytes(), 0, vec![]);
    while i < b.len() {
        let from = i;
        i += 1;
        if from > 0 && (b[from - 1].is_ascii_alphanumeric() || b"_.".contains(&b[from - 1])) { continue }
        let mut e = from + b"+-".contains(&b[from]) as usize;
        e += (b.get(e) == Some(&b'$')) as usize;
        if digits(b, e) == 0 { continue }
        while b.get(e).is_some_and(|c| c.is_ascii_digit() || *c == b',') { e += 1 }
        if b.get(e) == Some(&b'.') && digits(b, e + 1) > 0 { e += 1 + digits(b, e + 1) }
        if matches!(b.get(e), Some(b'e' | b'E')) {
            let x = e + 1 + matches!(b.get(e + 1), Some(b'+' | b'-')) as usize;
            if digits(b, x) > 0 { e = x + digits(b, x) }
        }
        out.push(&s[from..e]);
        i = e;
    }
    out
}
fn plain(m: &str) -> String { m.replace([',', '$'], "") }

/// Length of a date starting at i (2026-12-25, 2026-12, with a time after it). 0 when there is none.
fn date(b: &[u8], i: usize) -> usize {
    let two = |at: usize, lo: u8, hi: u8| digits(b, at) >= 2 && (lo..=hi).contains(&((b[at] - b'0') * 10 + b[at + 1] - b'0'));
    let is = |at: usize, c: u8| b.get(at) == Some(&c);
    let end = |at: usize| digits(b, at) == 0;
    if (i > 0 && b[i - 1].is_ascii_digit()) || digits(b, i) != 4 || !two(i, 19, 20) || !is(i + 4, b'-') || !two(i + 5, 1, 12) { return 0 }
    let mut e = if is(i + 7, b'-') && two(i + 8, 1, 31) && end(i + 10) { i + 10 } else if end(i + 7) { i + 7 } else { return 0 };
    if is(e, b'T') && two(e + 1, 0, 99) && is(e + 3, b':') && two(e + 4, 0, 99) {
        e += 6;
        if is(e, b':') && two(e + 1, 0, 99) { e += 3; if is(e, b'.') && digits(b, e + 1) > 0 { e += 1 + digits(b, e + 1) } }
        if is(e, b'Z') { e += 1 } else if (is(e, b'+') || is(e, b'-')) && two(e + 1, 0, 14) {
            let m = e + 3 + is(e + 3, b':') as usize;
            if two(m, 0, 59) && end(m + 2) && !is(m + 2, b'-') { e = m + 2 }
        }
    }
    e - i
}
fn without_dates(s: &str) -> String {
    let (b, mut i, mut out) = (s.as_bytes(), 0, vec![]);
    while i < b.len() { let n = date(b, i); if n > 0 { out.push(b' '); i += n } else { out.push(b[i]); i += 1 } }
    String::from_utf8(out).unwrap_or_default()
}

fn numbers(v: &Value, out: &mut Vec<f64>) {
    match v {
        Value::Object(o) => o.values().for_each(|x| numbers(x, out)),
        Value::Array(a) => a.iter().for_each(|x| numbers(x, out)),
        Value::String(s) => out.extend(written(s).iter().filter_map(|m| plain(m).parse::<f64>().ok())),
        Value::Number(n) => out.extend(n.as_f64()),
        _ => {}
    }
}

/// Values often computed from that coin's bars: change per bar · change against past closes · prices ±2, 3, 5 % from the last close.
fn derived(market: &Value) -> Vec<f64> {
    let mut out = vec![];
    for k in ["bars_4h", "bars_1d", "bars_1w"] {
        let b: Vec<(f64, f64)> = market[k].as_array().into_iter().flatten().filter_map(|r| Some((r[1].as_f64()?, r[4].as_f64()?))).collect();
        let Some(&(_, c)) = b.last() else { continue };
        out.extend(b.iter().filter(|r| r.0 != 0.0).map(|r| 100.0 * (r.1 / r.0 - 1.0)));
        out.extend(b[..b.len() - 1].iter().filter(|r| r.1 != 0.0).map(|r| 100.0 * (c / r.1 - 1.0)));
        out.extend(LEVELS.iter().flat_map(|w| [c * (1.0 + w), c * (1.0 - w)]));
    }
    out
}

fn hit(x: f64, tol: f64, pool: &[f64], units: &[f64]) -> bool {
    units.iter().any(|u| [x * u, -x * u].iter().any(|y| pool.get(pool.partition_point(|p| *p < y - tol * u)).is_some_and(|p| *p <= y + tol * u)))
}

/// The numbers without a source. Rounded to the digits written they count as the same ('1440' = 1435–1445). pool = values in the input, calc = values computed from bars (compared without changing units), both from the smallest up.
pub fn missing(reason: &str, pool: &[f64], calc: &[f64]) -> Vec<String> {
    let text = without_dates(reason);
    written(&text).into_iter().filter(|m| {
        let t = plain(m).to_lowercase();
        let x = t.parse::<f64>().unwrap_or(0.0).abs();
        if FRAME.contains(&x) { return false }
        let (head, exp) = t.split_once('e').unwrap_or((&t, "0"));
        let dp = head.split_once('.').map_or(0, |d| d.1.len()) as i32;
        let zeros = if dp > 0 { 0 } else { (head.len() - head.trim_end_matches('0').len()) as i32 };
        let tol = (0.5 * 10f64.powi(zeros - dp) + 1e-9) * 10f64.powi(exp.parse().unwrap_or(0));
        !hit(x, tol, pool, &UNITS) && !hit(x, tol, calc, &[1.0])
    }).map(String::from).collect()
}

/// Text of the reason → its numbers without a source. Only cycles after since (ISO) whose snapshot is still there.
pub fn by_reason(snapshots: &[Value], judgments: &[Value], since: &str) -> Map<String, Value> {
    let snaps: HashMap<&str, &Value> = snapshots.iter().filter_map(|r| Some((r["cycle"].as_str()?, &r["snapshot"]))).collect();
    let sorted = |mut v: Vec<f64>| { v.sort_by(f64::total_cmp); v };
    let mut out = Map::new();
    for r in judgments {
        let Some(snap) = r["cycle"].as_str().filter(|c| *c >= since).and_then(|c| snaps.get(c)) else { continue };
        let mut pool = vec![];
        numbers(snap, &mut pool);
        numbers(&r["positions_shown"], &mut pool);
        let pool = sorted(pool);
        for (coin, v) in r["decisions"].as_object().into_iter().flatten() {
            if let Some(why) = v["reason"].as_str().filter(|s| !s.is_empty()) { out.insert(why.into(), missing(why, &pool, &sorted(derived(&snap["market"][coin]))).into()); }
        }
    }
    out
}
