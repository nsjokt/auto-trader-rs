//! Price path of the replay — as the Python backtest/replay/market.HistoricalMarket (add_bars → path_arrays tv, _price_at, path_times).
use crate::data::Candle;
use std::collections::HashMap;

pub struct Path { pub interval_s: i64, pub t: Vec<f64>, pub p: Vec<f64> }

#[derive(Default)]
pub struct HistMarket { paths: HashMap<String, Path>, pub overrides: HashMap<String, f64> }

/// path_arrays (mode = tv): 4 corners per bar (open, the extreme nearer to the open, the other extreme, close) with `steps` interpolated points between them. Same order of arithmetic as numpy.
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

    /// add_bars(path="tv"): keeps only the path of the shortest bars of a symbol.
    pub fn add_bars_path(&mut self, sym: &str, interval_s: i64, bars: &[Candle], steps: usize) {
        if self.paths.get(sym).is_some_and(|p| p.interval_s <= interval_s) { return }
        let (t, p) = path_arrays(bars, interval_s, steps);
        self.paths.insert(sym.to_string(), Path { interval_s, t, p });
    }

    /// core/parity/minute_data.splice_minutes(tv): where there are 1-minute bars (a hole of up to 300 seconds still counts as one stretch) the path is replaced by the 1-minute path.
    pub fn splice_minutes(&mut self, sym: &str, m: &crate::data::Minutes) {
        let (Some(cur), false) = (self.paths.get_mut(sym), m.t.is_empty()) else { return };
        let bars: Vec<Candle> = (0..m.t.len()).map(|i| Candle { t: m.t[i], open: m.o[i], high: m.h[i], low: m.l[i], close: m.c[i], volume: 0.0 }).collect();
        let (t1, p1) = path_arrays(&bars, 60, 1);
        let (mut segs, mut a) = (vec![], m.t[0]);
        for w in m.t.windows(2) { if w[1] - w[0] > 300.0 { segs.push((a, w[0] + 60.0)); a = w[1] } }
        segs.push((a, m.t[m.t.len() - 1] + 60.0));
        let kept = cur.t.iter().copied().zip(cur.p.iter().copied()).filter(|(t, _)| { let i = segs.partition_point(|s| s.0 <= *t); i == 0 || *t >= segs[i - 1].1 });
        let mut all: Vec<(f64, f64)> = kept.chain(t1.into_iter().zip(p1)).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));                    // stable sort = for equal times the path that was there comes first
        (cur.t, cur.p) = all.into_iter().unzip();
    }

    pub fn path(&self, sym: &str) -> Option<&Path> { self.paths.get(sym) }

    /// _price_at: last point of the path at or before t (searchsorted right − 1).
    pub fn price_at(&self, sym: &str, t: f64) -> Option<f64> {
        if let Some(&v) = self.overrides.get(sym) { return Some(v) }     // so that the order gets exactly the fill price of the 1-minute watch (stop line, open of a gap)
        let p = self.paths.get(sym)?;
        let i = p.t.partition_point(|&x| x <= t);
        if i == 0 { None } else { Some(p.p[i - 1]) }
    }

    /// path_times: the sorted union of all path times.
    pub fn path_times(&self) -> Vec<f64> {
        let mut v: Vec<f64> = self.paths.values().flat_map(|p| p.t.iter().copied()).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v.dedup();
        v
    }
}

/// HistoricalMarket.get_orderbook: one price → one level a side (bid = px(1 − half spread), ask = px(1 + half spread), size = depth ÷ px). No price or 0 = an empty book.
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
