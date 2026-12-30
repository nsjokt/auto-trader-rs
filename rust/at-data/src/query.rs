//! 조회 — core/marketdata/query.py·equity.adjust 와 같은 규칙. 봉을 지어내지 않는다: 빈 칸은 gaps 로만 알린다.
use crate::{calendar::Calendar, store::Row};

/// 요청 창: n = 마지막 봉에서 거꾸로 n 칸(빈 칸도 한 칸) · [start, end) · since 뒤만.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ask { pub n: Option<i64>, pub start: Option<i64>, pub end: Option<i64>, pub since: Option<i64> }

/// gaps = 창 안에서 봉이 없는 [첫 칸, 끝 칸(포함)]. lag_s = 지금 − 마지막 봉 마감.
#[derive(Debug, Default, PartialEq)]
pub struct Bars<'a> { pub rows: &'a [Row], pub gaps: Vec<(i64, i64)>, pub last_closed: Option<i64>, pub lag_s: Option<f64>, pub flags: u32 }

/// d = 시각순 봉, step = 봉 길이, grid = 봉이 있어야 할 자리를 아는 주식 달력. None = 고정 간격.
pub fn bars<'a>(d: &'a [Row], step: i64, grid: Option<&dyn Calendar>, ask: Ask, now_ms: i64) -> Bars<'a> {
    let (Some(t0), Some(last)) = (d.first().map(|r| r.open_time), d.last().map(|r| r.open_time)) else { return Bars::default() };
    let (mut lo, mut hi) = (ask.start.unwrap_or(t0), last);
    if let Some(n) = ask.n {
        lo = match grid {
            // 거래일 n개를 덮는 넉넉한 구간(연 252거래일·휴장)
            Some(c) => { let g = c.opens(last - (n * 3 / 2 + 30) * 86_400_000, last); g[g.len().saturating_sub(n.max(1) as usize)..].first().copied().unwrap_or(last) }
            None => last - (n - 1) * step,
        };
    } else if let Some(e) = ask.end { hi = hi.min(e - step) }
    if let Some(s) = ask.since { lo = lo.max(s + step) }
    lo = lo.max(t0);                                            // 첫 봉 앞(상장 전)은 빈 칸이 아니다
    if grid.is_none() { lo += (t0 - lo).rem_euclid(step) }
    let a = d.partition_point(|r| r.open_time < lo);
    let rows = &d[a..d.partition_point(|r| r.open_time <= hi).max(a)];
    let want = match grid { Some(c) if lo <= hi => c.opens(lo, hi), Some(_) => vec![], None => (lo..=hi).step_by(step as usize).collect() };
    let mut gaps: Vec<(i64, i64)> = vec![];
    for t in want.into_iter().filter(|t| rows.binary_search_by_key(t, |r| r.open_time).is_err()) {
        match gaps.last_mut() { Some(g) if grid.is_none() && g.1 + step == t => g.1 = t, _ => gaps.push((t, t)) }
    }
    Bars { rows, gaps, last_closed: Some(last), lag_s: Some((now_ms - last - step) as f64 / 1000.0), flags: rows.iter().fold(0, |f, r| f | r.flag) }
}

/// 기업행동 하나(주식). dividend 는 출처의 값 그대로(지금 주식 수 기준)라 뒤에 분할이 있으면 저장된 원가격과 단위가 다르다 — 배당 조정(split_dividend)을 부르는 곳이 없어 두었다. 쓰게 되면 그 뒤 분할의 곱을 곱해야 한다(이미 적힌 줄도). 없는 쪽 = 0. split = 새 주 / 옛 주(2:1 → 2).
#[derive(Clone, Debug, PartialEq)]
pub struct Action { pub open_time: i64, pub dividend: f64, pub split: f64 }

/// 원가격 → 분할(과 dividends 면 배당까지) 조정가. 분할일 앞 봉 = 가격 ÷ 비율·거래량 × 비율, 배당락 앞 봉 = 가격 × (1 − 배당 / 전날 원종가).
pub fn adjust(rows: &[Row], acts: &[Action], dividends: bool) -> Vec<Row> {
    let mut out = rows.to_vec();
    for a in acts {
        let n = rows.partition_point(|r| r.open_time < a.open_time);
        let mut f = if a.split > 0.0 { 1.0 / a.split } else { 1.0 };
        if let (true, Some(prev)) = (dividends && a.dividend > 0.0, rows[..n].last()) { f *= 1.0 - a.dividend / prev.close }
        for r in &mut out[..n] {
            for x in [&mut r.open, &mut r.high, &mut r.low, &mut r.close] { *x *= f }
            if a.split > 0.0 { r.base_vol *= a.split }
        }
    }
    out
}
