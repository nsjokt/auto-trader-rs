//! 리플레이 가격 경로 — Python backtest/replay/market.HistoricalMarket(add_bars → path_arrays tv · _price_at · path_times).
use crate::data::Candle;
use std::collections::HashMap;

pub struct Path { pub interval_s: i64, pub t: Vec<f64>, pub p: Vec<f64> }

#[derive(Default)]
pub struct HistMarket { paths: HashMap<String, Path>, pub overrides: HashMap<String, f64> }

/// path_arrays(mode = tv): 봉마다 꼭짓점 4개(시가·시가에 가까운 극값·반대 극값·종가) 사이를 steps 개로 보간. numpy 와 같은 산술 순서.
pub fn path_arrays(bars: &[Candle], interval_s: i64, steps: usize) -> (Vec<f64>, Vec<f64>) {
    let iv = interval_s as f64;
    let n = bars.len() * (1 + 3 * steps);
    let (mut tt, mut pp) = (Vec::with_capacity(n), Vec::with_capacity(n));
    for c in bars {
        let hi_first = (c.high - c.open) <= (c.open - c.low);
        let (a, b) = if hi_first { (c.high, c.low) } else { (c.low, c.high) };
        let kt = [c.t, c.t + iv / 3.0, c.t + 2.0 * iv / 3.0, c.t + iv - 1e-3];
        let kp = [c.open, a, b, c.close];
        tt.push(kt[0]); pp.push(kp[0]);
        for s in 0..3 {
            for k in 1..=steps {
                let f = k as f64 / steps as f64;
                tt.push(kt[s] + (kt[s + 1] - kt[s]) * f);
                pp.push(kp[s] + (kp[s + 1] - kp[s]) * f);
            }
        }
    }
    (tt, pp)
}

impl HistMarket {
    pub fn new() -> Self { Self::default() }

    /// add_bars(path="tv"): 심볼마다 가장 짧은 봉의 경로만 남긴다.
    pub fn add_bars_path(&mut self, sym: &str, interval_s: i64, bars: &[Candle], steps: usize) {
        if self.paths.get(sym).is_some_and(|p| p.interval_s <= interval_s) { return }
        let (t, p) = path_arrays(bars, interval_s, steps);
        self.paths.insert(sym.to_string(), Path { interval_s, t, p });
    }

    /// core/parity/minute_data.splice_minutes(tv): 1분봉이 있는 구간(빈칸 300초까지 한 구간)만 1분 경로로 바꾼다.
    pub fn splice_minutes(&mut self, sym: &str, m: &crate::data::Minutes) {
        let (Some(cur), false) = (self.paths.get_mut(sym), m.t.is_empty()) else { return };
        let bars: Vec<Candle> = (0..m.t.len()).map(|i| Candle { t: m.t[i], open: m.o[i], high: m.h[i], low: m.l[i], close: m.c[i], volume: 0.0 }).collect();
        let (t1, p1) = path_arrays(&bars, 60, 1);
        let (mut segs, mut a) = (vec![], m.t[0]);
        for w in m.t.windows(2) { if w[1] - w[0] > 300.0 { segs.push((a, w[0] + 60.0)); a = w[1] } }
        segs.push((a, m.t[m.t.len() - 1] + 60.0));
        let kept = cur.t.iter().copied().zip(cur.p.iter().copied()).filter(|(t, _)| { let i = segs.partition_point(|s| s.0 <= *t); i == 0 || *t >= segs[i - 1].1 });
        let mut all: Vec<(f64, f64)> = kept.chain(t1.into_iter().zip(p1)).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));                    // 안정 정렬 = 같은 시각이면 기존 경로가 먼저
        (cur.t, cur.p) = all.into_iter().unzip();
    }

    pub fn path(&self, sym: &str) -> Option<&Path> { self.paths.get(sym) }

    /// _price_at: t 이하 마지막 경로 점(searchsorted right − 1).
    pub fn price_at(&self, sym: &str, t: f64) -> Option<f64> {
        if let Some(&v) = self.overrides.get(sym) { return Some(v) }     // 1분 감시 체결가(손절선·갭 시가)를 주문이 그대로 받게
        let p = self.paths.get(sym)?;
        let i = p.t.partition_point(|&x| x <= t);
        if i == 0 { None } else { Some(p.p[i - 1]) }
    }

    /// path_times: 모든 경로 시각의 정렬된 합집합.
    pub fn path_times(&self) -> Vec<f64> {
        let mut v: Vec<f64> = self.paths.values().flat_map(|p| p.t.iter().copied()).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v.dedup();
        v
    }
}

/// HistoricalMarket.get_orderbook: 가격 하나 → 단 하나씩(bid = px(1−반스프레드), ask = px(1+반스프레드), 수량 = 깊이 ÷ px). 가격 없음·0 = 빈 호가.
pub fn synthetic_book(px: Option<f64>, half_spread: f64, depth_usd: f64) -> (Vec<at_core::fill::Level>, Vec<at_core::fill::Level>) {
    use at_core::fill::Level;
    match px {
        Some(p) if p != 0.0 => {
            let q = depth_usd / p;
            (vec![Level { price: p * (1.0 - half_spread), size: q }], vec![Level { price: p * (1.0 + half_spread), size: q }])
        }
        _ => (vec![], vec![]),
    }
}
