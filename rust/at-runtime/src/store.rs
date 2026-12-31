//! Reads the store of the market data service — the same bars as the Python core/marketdata (store.Store._files_frame, available_at, client._Snapshot.candles).
//! Replay = bars cut as of a time (published ≤ now). Live reads the same store (backtest = live).
use crate::data::{read_cols, Res};
use std::path::Path;

pub const BACKFILL_LAG_MS: i64 = 7 * 86_400_000;
/// How long to wait for the bar just closed = its close + this time (LATE_WAIT_S of the Python core/marketdata/spec — held by the golden kind=view).
pub const LATE_WAIT_MS: i64 = 20_000;

pub fn tf_ms(tf: &str) -> Res<i64> {
    let (n, u) = tf.split_at(tf.char_indices().last().map_or(0, |x| x.0));
    let n: i64 = n.parse().map_err(|_| format!("unknown bar length: {tf}"))?;
    Ok(n * match u { "m" => 60_000, "h" => 3_600_000, "d" => 86_400_000, "w" => 604_800_000, _ => return Err(format!("unknown bar length: {tf}")) })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar { pub t_ms: i64, pub open: f64, pub high: f64, pub low: f64, pub close: f64, pub volume: f64 }

/// The fixed table of one series (in time order) + when each bar became available.
pub struct BarStore { pub step: i64, t: Vec<i64>, avail: Vec<i64>, cols: [Vec<f64>; 5] }

impl BarStore {
    /// root = the store (…/market), series = venue/market/base/tf. Reads only the files of the manifest.
    pub fn open(root: &Path, venue: &str, market: &str, base: &str, tf: &str) -> Res<Self> {
        let key = format!("{venue}/{market}/{base}/{tf}");
        let corr = root.join("corrections.jsonl");
        if corr.exists() {
            let txt = std::fs::read_to_string(&corr).map_err(|e| e.to_string())?;
            for ln in txt.lines().filter(|l| !l.trim().is_empty()) {
                let v: serde_json::Value = match serde_json::from_str(ln) {
                    Err(e) if !ln.contains(&key) => { eprintln!("{}: skipping a line that cannot be read (another series): {e}", corr.display()); continue }      // one line cut off while being written does not stop every symbol
                    r => r.map_err(|e| format!("{}: {e}", corr.display()))?,
                };
                if v["series"] == key.as_str() { return Err(format!("series {key} has a correction record — Rust has no way to apply corrections yet")); }
            }
        }
        let dir = root.join(&key);
        let man: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).map_err(|e| format!("{key}: {e}"))?)
            .map_err(|e| format!("{key} manifest: {e}"))?;
        let mut files: Vec<_> = man["files"].as_object().ok_or(format!("{key}: no files"))?.iter().collect();
        files.sort_by_key(|f| f.0);
        let mut rows: Vec<(i64, i64, [f64; 5])> = vec![];
        for (f, m) in files {
            let mut c = read_cols(&dir.join(f), &["open_time", "ingested_at", "open", "high", "low", "close", "base_vol"])?.into_iter();
            let (t, ing) = (c.next().unwrap().i()?, c.next().unwrap().i()?);
            let v: Vec<Vec<f64>> = c.map(|x| x.f()).collect::<Res<_>>()?;
            if m["rows"].as_u64().is_some_and(|n| (t.len() as u64) < n) { return Err(format!("{key} {f}: the list says {} bars, the file has {}", m["rows"], t.len())) }      // more than listed = a bar just written (the bar file comes before the list)
            if let Some(i) = (0..t.len()).find(|&i| v[..4].iter().any(|c| !c[i].is_finite() || c[i] <= 0.0) || !v[4][i].is_finite() || v[4][i] < 0.0) { return Err(format!("{key} {f}: odd value in bar {} {:?}", t[i], [v[0][i], v[1][i], v[2][i], v[3][i], v[4][i]])) }
            rows.extend((0..t.len()).map(|i| (t[i], ing[i], [v[0][i], v[1][i], v[2][i], v[3][i], v[4][i]])));
        }
        rows.sort_by_key(|r| r.0);
        if let Some(w) = rows.windows(2).find(|w| w[0].0 == w[1].0) {
            return Err(format!("{key}: the same bar time twice {} — not accepted, the Python sort order is undefined", w[0].0));
        }
        let step = tf_ms(tf)?;
        let mut s = BarStore { step, t: vec![], avail: vec![], cols: Default::default() };
        let first = rows.iter().map(|r| r.1).min().unwrap_or(0);
        for (t, ing, v) in rows {
            s.push(t, ing, first, v);
        }
        Ok(s)
    }

    /// first = when collecting this series began (first ingested_at). Bars closed before that = the first backfill → taken as visible at their close (same rule as the Python available_at).
    fn push(&mut self, t: i64, ing: i64, first: i64, v: [f64; 5]) {
        let close = t + self.step;
        self.avail.push(if ing - close > BACKFILL_LAG_MS || close <= first { close } else { ing });
        self.t.push(t);
        for k in 0..5 { self.cols[k].push(v[k]); }
    }

    /// A table given directly (tests, bars received live). t must ascend.
    pub fn from_rows(step: i64, t: &[i64], ing: &[i64], cols: [&[f64]; 5]) -> Res<Self> {
        if t.windows(2).any(|w| w[0] >= w[1]) { return Err("bar times are not ascending".into()) }
        let mut s = BarStore { step, t: vec![], avail: vec![], cols: Default::default() };
        let first = ing.iter().copied().min().unwrap_or(0);
        for i in 0..t.len() { s.push(t[i], ing[i], first, [cols[0][i], cols[1][i], cols[2][i], cols[3][i], cols[4][i]]); }
        Ok(s)
    }

    pub fn avail(&self) -> &[i64] { &self.avail }
    /// When the last bar closed (ms).
    pub fn end(&self) -> Option<i64> { self.t.last().map(|t| t + self.step) }

    /// Was the bar of open_ms (or a later one) stored by now_ms.
    pub fn has(&self, open_ms: i64, now_ms: i64) -> bool { self.t.iter().zip(&self.avail).rev().take_while(|(t, _)| **t >= open_ms).any(|(_, a)| *a <= now_ms) }

    /// When the bar of open_ms was stored (ms). None = it never came.
    pub fn came(&self, open_ms: i64) -> Option<i64> { self.t.binary_search(&open_ms).ok().map(|i| self.avail[i]) }

    /// The bars an engine sees (ReplayBars.candles): one stored within close + LATE_WAIT is waited for and seen; when it has not come yet the list is empty (it is judged when it comes — Ctx.arrived).
    pub fn view(&self, now_ms: i64, n: i64) -> Vec<Bar> {
        let exp = now_ms.div_euclid(self.step) * self.step - self.step;
        let out = self.candles(now_ms.max(exp + self.step + LATE_WAIT_MS), n);
        if out.last().is_some_and(|b| b.t_ms >= exp) { out } else { vec![] }
    }

    /// _Snapshot.candles(now_ms, n): the available bars within a window of n bar lengths (by time) back from the last available one.
    pub fn candles(&self, now_ms: i64, n: i64) -> Vec<Bar> {
        // a bar is available only after its close, so bars that began after now need no look → from there back to the first available one (so that a replay does not go through the whole table on every bar)
        let Some(li) = (0..self.t.partition_point(|&t| t <= now_ms)).rev().find(|&i| self.avail[i] <= now_ms) else { return vec![] };
        let (last, t0) = (self.t[li], self.t[0]);
        let mut lo = (last - (n - 1) * self.step).max(t0);
        lo += (-(lo - t0)).rem_euclid(self.step);
        self.rows(self.t.partition_point(|&t| t < lo)..li + 1).filter(|(i, _)| self.avail[*i] <= now_ms).map(|(_, b)| b).collect()
    }

    fn rows(&self, r: std::ops::Range<usize>) -> impl Iterator<Item = (usize, Bar)> + '_ {
        let c = &self.cols;
        r.map(move |i| (i, Bar { t_ms: self.t[i], open: c[0][i], high: c[1][i], low: c[2][i], close: c[3][i], volume: c[4][i] }))
    }

    /// Stored bars with after < open ≤ to (whatever their availability — for carrying on a Pine table).
    pub fn after(&self, after: i64, to: i64) -> Vec<Bar> { self.rows(self.t.partition_point(|&t| t <= after)..self.t.partition_point(|&t| t <= to).max(self.t.partition_point(|&t| t <= after))).map(|(_, b)| b).collect() }
}
