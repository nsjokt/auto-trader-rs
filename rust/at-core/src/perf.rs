//! 성과 지표 — `core/perf_metrics.py` from_run(RunResult → from_result, with_periods 없음) 이식.
//! 자본 곡선 시각 = epoch 초(UTC). 일별 = UTC 날짜별 마지막 값, 빈 날은 앞 값(pandas resample("1D").last().ffill()).
//! shortcut: 연도별·월별(with_periods)은 아직 없음 — 대시보드 차트 백테를 옮길 때(P3) 추가.

const ANNUAL: f64 = 365.25 * 86400.0;

#[derive(Clone, Debug, PartialEq)]
pub struct PerfMetrics {
    pub cagr: f64,
    pub cum_return: f64,
    pub mdd: f64,
    pub calmar: f64,
    pub sharpe: f64,
    pub sortino: f64,
    pub win_rate: f64,
    pub n_trades: usize,
    pub years: f64,
    pub final_capital: f64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PerfError {
    /// 기간이 아주 짧아 연환산 거듭제곱이 넘침(Python OverflowError)
    Overflow,
}

fn mean(x: &[f64]) -> f64 {
    x.iter().sum::<f64>() / x.len() as f64
}

/// 표본 표준편차(ddof=1, 두 번 훑기). 합은 순서대로 더함 — numpy 는 짝지어 더해 마지막 자리만 다르다(허용 오차 안). 원소 2개 미만이면 NaN.
fn std(x: &[f64]) -> f64 {
    if x.len() < 2 {
        return f64::NAN;
    }
    let m = mean(x);
    (x.iter().map(|v| (v - m) * (v - m)).sum::<f64>() / (x.len() - 1) as f64).sqrt()
}

/// 자본 곡선 → 일별 자본(같은 시각은 뒤 값). 점 2개 미만이거나 첫 값 ≤ 0 이면 None.
pub fn daily_equity(eq: &[(i64, f64)]) -> Option<Vec<f64>> {
    let mut m = std::collections::BTreeMap::new();
    for &(t, c) in eq {
        m.insert(t, c);
    }
    let first = *m.values().next()?;
    if m.len() < 2 || first <= 0.0 {
        return None;
    }
    let day = |t: i64| t.div_euclid(86400);
    let (d0, d1) = (day(*m.keys().next().unwrap()), day(*m.keys().next_back().unwrap()));
    let mut out = vec![f64::NAN; (d1 - d0 + 1) as usize];
    for (&t, &c) in &m {
        out[(day(t) - d0) as usize] = c;               // 정렬 순회라 그날 마지막 값이 남는다
    }
    for i in 1..out.len() {
        if out[i].is_nan() {
            out[i] = out[i - 1];
        }
    }
    Some(out)
}

/// run_backtest 결과 → 지표. 곡선이 비었거나 최종 자본 ≤ 0 이면 Ok(None). pnls 의 None = 0.
pub fn from_run(eq: &[(i64, f64)], pnls: &[Option<f64>], initial: f64, final_capital: f64) -> Result<Option<PerfMetrics>, PerfError> {
    if eq.is_empty() || final_capital <= 0.0 {
        return Ok(None);
    }
    let (mut peak, mut mdd_r) = (None::<f64>, 0.0f64);
    for &(_, c) in eq {                                  // 입력 순서 그대로(정렬 안 함 — Python RunResult)
        if peak.map_or(true, |p| c > p) {
            peak = Some(c);
        }
        if let Some(p) = peak.filter(|p| *p > 0.0) {
            mdd_r = mdd_r.min((c - p) / p);
        }
    }
    let wins = pnls.iter().filter(|p| p.unwrap_or(0.0) > 0.0).count();
    let win_rate = if pnls.is_empty() { 0.0 } else { wins as f64 / pnls.len() as f64 * 100.0 };
    let yrs = (eq[eq.len() - 1].0 - eq[0].0) as f64 / ANNUAL;
    let fc = final_capital;
    let cum = (fc / initial - 1.0) * 100.0;
    let cagr = if yrs > 0.0 {
        let g = (fc / initial).powf(1.0 / yrs);
        if g.is_infinite() {
            return Err(PerfError::Overflow);
        }
        (g - 1.0) * 100.0
    } else {
        -100.0
    };
    let mdd = mdd_r * 100.0;
    let calmar = if mdd.abs() > 1e-9 { cagr / mdd.abs() } else { 0.0 };
    let (mut sharpe, mut sortino) = (0.0, 0.0);
    if let Some(de) = daily_equity(eq).filter(|d| d.len() > 5) {
        let r: Vec<f64> = de.windows(2).map(|w| w[1] / w[0] - 1.0).collect();
        let sd = std(&r);
        if sd > 1e-12 {
            sharpe = mean(&r) / sd * 365f64.sqrt();
        }
        let dn: Vec<f64> = r.iter().copied().filter(|x| *x < 0.0).collect();
        let dsd = std(&dn);                              // 1개면 NaN → 0 (pandas 와 같음)
        if !dn.is_empty() && dsd > 1e-12 {
            sortino = mean(&r) / dsd * 365f64.sqrt();
        }
    }
    Ok(Some(PerfMetrics { cagr, cum_return: cum, mdd, calmar, sharpe, sortino, win_rate, n_trades: pnls.len(), years: yrs, final_capital: fc }))
}
