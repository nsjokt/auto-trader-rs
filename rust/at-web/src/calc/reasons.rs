//! 판단 이유에 적힌 숫자가 그 주기의 입력에 있었는가(scripts/live_judge/check_reasons.py 의 규칙). 손익은 보지 않는다.
//! 입력 = 스냅샷 + 프롬프트에 보여 준 보유. 그대로 없으면 그 코인 봉에서 계산해 낼 수 있는 값인지 본다. 그래도 없으면 '근거를 못 찾은 숫자'.
use serde_json::{Map, Value};
use std::collections::HashMap;

const FRAME: [f64; 9] = [1.0, 2.0, 3.0, 4.0, 7.0, 12.0, 24.0, 30.0, 72.0];      // 봉 주기·보유 시간·손절 폭 이름에 쓰는 수
const UNITS: [f64; 5] = [1.0, 0.01, 1e3, 1e6, 1e9];                               // 그대로 · % · k · M · B
const LEVELS: [f64; 3] = [0.02, 0.03, 0.05];                                      // 틀의 손절·익절·트레일 폭

fn digits(b: &[u8], i: usize) -> usize { b[i.min(b.len())..].iter().take_while(|c| c.is_ascii_digit()).count() }

/// 글에 적힌 숫자들(앞에 붙은 부호·$, 자리 쉼표, 소수, 지수까지). 낱말에 붙은 숫자(sma20)는 아니다.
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

/// i 에서 시작하는 날짜(2026-12-25, 2026-12, 뒤에 시각이 붙은 것)의 길이. 없으면 0.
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

/// 그 코인 봉에서 흔히 계산해 쓰는 값: 봉마다 등락률 · 지난 종가 대비 등락률 · 마지막 종가의 ±2·3·5% 가격.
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

/// 근거를 못 찾은 숫자들. 적은 자릿수만큼의 반올림은 같은 값으로 본다('1440' = 1435~1445). pool = 입력에 있는 값, calc = 봉에서 계산한 값(단위를 바꾸지 않고 견준다), 둘 다 작은 것부터.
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

/// 이유 글 → 근거를 못 찾은 숫자들. since(ISO) 뒤의 주기만, 스냅샷이 남은 것만.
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
