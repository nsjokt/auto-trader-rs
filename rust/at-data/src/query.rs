//! Queries — same rules as the old Python query and equity adjustment. No bar is made up: a hole is only told in gaps.
use crate::{calendar::Calendar, store::Row};

/// The window asked for: n = n slots back from the last bar (a hole counts as a slot) · [start, end) · only after since.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ask { pub n: Option<i64>, pub start: Option<i64>, pub end: Option<i64>, pub since: Option<i64> }

/// gaps = [first slot, last slot (included)] without a bar inside the window. lag_s = now − close of the last bar.
#[derive(Debug, Default, PartialEq)]
pub struct Bars<'a> { pub rows: &'a [Row], pub gaps: Vec<(i64, i64)>, pub last_closed: Option<i64>, pub lag_s: Option<f64>, pub flags: u32 }

/// d = bars by time, step = bar length, grid = the stock calendar that knows where a bar must be. None = a fixed interval.
pub fn bars<'a>(d: &'a [Row], step: i64, grid: Option<&dyn Calendar>, ask: Ask, now_ms: i64) -> Bars<'a> {
    let (Some(t0), Some(last)) = (d.first().map(|r| r.open_time), d.last().map(|r| r.open_time)) else { return Bars::default() };
    let (mut lo, mut hi) = (ask.start.unwrap_or(t0), last);
    if let Some(n) = ask.n {
        lo = match grid {
            // A span ample enough to cover n trading days (252 a year, holidays)
            Some(c) => { let g = c.opens(last - (n * 3 / 2 + 30) * 86_400_000, last); g[g.len().saturating_sub(n.max(1) as usize)..].first().copied().unwrap_or(last) }
            None => last - (n - 1) * step,
        };
    } else if let Some(e) = ask.end { hi = hi.min(e - step) }
    if let Some(s) = ask.since { lo = lo.max(s + step) }
    lo = lo.max(t0);                                            // before the first bar (not listed yet) is not a hole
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

/// One corporate action (stocks). dividend is the source's own value (in today's number of shares), so with a split after it its unit differs from the stored raw price — left so because nobody calls the dividend adjustment (split_dividend). Before using it, multiply by the splits that came after (rows already written too). The one that does not apply = 0. split = new shares / old shares (2:1 → 2).
#[derive(Clone, Debug, PartialEq)]
pub struct Action { pub open_time: i64, pub dividend: f64, pub split: f64 }

/// Raw price → adjusted for splits (and with `dividends` for dividends too). Bars before a split = price ÷ ratio, volume × ratio; bars before an ex-dividend day = price × (1 − dividend / raw close of the day before).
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
