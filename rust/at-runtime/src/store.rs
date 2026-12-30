//! 시세 서비스 저장소 읽기 — Python core/marketdata(store.Store._files_frame·available_at, client._Snapshot.candles)와 같은 봉.
//! 리플레이 = as_of(공개 시각 ≤ 지금)로 자른 봉. 라이브도 같은 저장소를 읽는다(백테 = 라이브).
use crate::data::{read_cols, Res};
use std::path::Path;

pub const BACKFILL_LAG_MS: i64 = 7 * 86_400_000;
/// 방금 닫힌 봉을 기다리는 기한 = 봉 마감 + 이 시간(Python core/marketdata/spec.LATE_WAIT_S 와 같은 값 — 골든 kind=view 가 지킨다).
pub const LATE_WAIT_MS: i64 = 20_000;

pub fn tf_ms(tf: &str) -> Res<i64> {
    let (n, u) = tf.split_at(tf.char_indices().last().map_or(0, |x| x.0));
    let n: i64 = n.parse().map_err(|_| format!("unknown bar length: {tf}"))?;
    Ok(n * match u { "m" => 60_000, "h" => 3_600_000, "d" => 86_400_000, "w" => 604_800_000, _ => return Err(format!("unknown bar length: {tf}")) })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar { pub t_ms: i64, pub open: f64, pub high: f64, pub low: f64, pub close: f64, pub volume: f64 }

/// 한 시리즈의 고정 표(시각순) + 공개 시각.
pub struct BarStore { pub step: i64, t: Vec<i64>, avail: Vec<i64>, cols: [Vec<f64>; 5] }

impl BarStore {
    /// root = 저장소(…/market), 시리즈 = venue/market/base/tf. 매니페스트 파일만 읽는다.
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

    /// first = 이 시리즈 수집 시작(첫 ingested_at). 그 전에 마감한 봉 = 첫 백필 → 마감 시각에 보인 것으로(Python available_at 과 같은 규칙).
    fn push(&mut self, t: i64, ing: i64, first: i64, v: [f64; 5]) {
        let close = t + self.step;
        self.avail.push(if ing - close > BACKFILL_LAG_MS || close <= first { close } else { ing });
        self.t.push(t);
        for k in 0..5 { self.cols[k].push(v[k]); }
    }

    /// 표를 직접(시험·라이브 수신 봉). t 는 오름차순이어야 한다.
    pub fn from_rows(step: i64, t: &[i64], ing: &[i64], cols: [&[f64]; 5]) -> Res<Self> {
        if t.windows(2).any(|w| w[0] >= w[1]) { return Err("bar times are not ascending".into()) }
        let mut s = BarStore { step, t: vec![], avail: vec![], cols: Default::default() };
        let first = ing.iter().copied().min().unwrap_or(0);
        for i in 0..t.len() { s.push(t[i], ing[i], first, [cols[0][i], cols[1][i], cols[2][i], cols[3][i], cols[4][i]]); }
        Ok(s)
    }

    pub fn avail(&self) -> &[i64] { &self.avail }
    /// 마지막 봉이 닫힌 시각(ms).
    pub fn end(&self) -> Option<i64> { self.t.last().map(|t| t + self.step) }

    /// open_ms(또는 그 뒤) 봉이 now_ms 까지 저장됐나.
    pub fn has(&self, open_ms: i64, now_ms: i64) -> bool { self.t.iter().zip(&self.avail).rev().take_while(|(t, _)| **t >= open_ms).any(|(_, a)| *a <= now_ms) }

    /// open_ms 봉이 저장된 시각(ms). None = 끝내 안 온 봉.
    pub fn came(&self, open_ms: i64) -> Option<i64> { self.t.binary_search(&open_ms).ok().map(|i| self.avail[i]) }

    /// 엔진이 보는 봉(ReplayBars.candles): 마감 + LATE_WAIT 안에 저장된 봉은 기다려서 보고, 아직 안 왔으면 빈 목록(오면 그때 다시 판단한다 — Ctx.arrived).
    pub fn view(&self, now_ms: i64, n: i64) -> Vec<Bar> {
        let exp = now_ms.div_euclid(self.step) * self.step - self.step;
        let out = self.candles(now_ms.max(exp + self.step + LATE_WAIT_MS), n);
        if out.last().is_some_and(|b| b.t_ms >= exp) { out } else { vec![] }
    }

    /// _Snapshot.candles(now_ms, n): 공개된 봉 중 마지막 봉부터 n 봉 길이 창(시각 기준) 안의 공개된 봉.
    pub fn candles(&self, now_ms: i64, n: i64) -> Vec<Bar> {
        // 공개 시각 ≥ 봉 마감이라 now 뒤에 시작한 봉은 볼 것도 없다 → 거기서부터 거꾸로 첫 공개 봉(리플레이가 봉마다 전체를 훑지 않게)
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

    /// 저장된 봉 중 after < 시작 ≤ to(공개 시각은 안 본다 — Pine 표를 이어 갈 때).
    pub fn after(&self, after: i64, to: i64) -> Vec<Bar> { self.rows(self.t.partition_point(|&t| t <= after)..self.t.partition_point(|&t| t <= to).max(self.t.partition_point(|&t| t <= after))).map(|(_, b)| b).collect() }
}
