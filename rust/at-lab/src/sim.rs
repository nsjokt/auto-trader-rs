//! 모의 체결과 지표 — 옛 scripts/candidate_bt/_common.py 의 simulate·finalize. 규칙 칸이 기본값이면 숫자가 같다.
//! 신호는 다 끝난 봉에서, 진입·조건 청산·만기는 다음 봉 시가, 손절·익절만 봉 안에서. 자본 전액 복리라 매매 크기가 아니라 신호의 힘을 재는 값이다.
use crate::data::{Bars, Sym};
use crate::Res;

pub const INIT: f64 = 1000.0;
const YEAR: f64 = 365.25 * 86400.0;

/// 청산 규칙. 0·""·false = 쓰지 않음(원본과 같음). 비율은 0.05 = 5%.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    /// 만기: 진입부터 체결 봉 몇 개.
    pub hold: usize,
    pub stop: f64,
    pub take: f64,
    /// 체결을 이 주기의 봉으로 본다("" = 신호 봉).
    pub path: &'static str,
    /// 봉의 시가부터 본다: 만기·조건 청산이 그 봉의 손절보다 먼저고, 손절선을 넘어 시작한 봉은 시가로 체결.
    pub open_first: bool,
    /// 손절 체결이 더 미끄러지는 비율.
    pub stop_slip: f64,
    /// 만기까지(그리고 한 봉 늦어도) 자료가 있는 신호만.
    pub whole: bool,
    /// 손절해도 원래 만기까지 다시 들어가지 않는다. 만기 시가에는 바로 들어갈 수 있다.
    pub lock: bool,
}
pub const PLAIN: Rules = Rules { hold: 0, stop: 0.0, take: 0.0, path: "", open_first: false, stop_slip: 0.0, whole: false, lock: false };

/// 신호 봉마다: dir = 끝난 뒤 다음 시가에 +1 산다 · −1 판다 · 0. exit = 다음 시가에 닫는다(비면 조건 청산 없음).
/// 옮긴 Pine 스크립트처럼 스스로 체결까지 정한 것은 fills 에 거래를 바로 적는다(dir·exit 는 비운다). stop = 신호를 못 만든 까닭.
#[derive(Clone, Debug, Default)]
pub struct Signals { pub dir: Vec<i8>, pub exit: Vec<bool>, pub fills: Option<Vec<Fill>>, pub stop: String, /** 봉 안의 선에서 닫은 거래의 수 */ pub inside: usize }
/// 신호 봉 자리와 값으로 적은 거래 하나. exit 없음 = 아직 들고 있다. 앞 거래와 겹치지 않는다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill { pub side: i8, pub entry: (usize, f64), pub exit: Option<(usize, f64)> }
impl Fill {
    /// k 번째 봉까지만 봤을 때의 이 거래. 아직 열려 있으면 진입가는 보지 않는다(더 사면 평균이 바뀐다).
    pub fn upto(self, k: usize) -> Option<Fill> {
        let exit = self.exit.filter(|x| x.0 <= k);
        (self.entry.0 <= k).then(|| Fill { exit, entry: (self.entry.0, if exit.is_some() { self.entry.1 } else { 0.0 }), ..self })
    }
}

/// ret = 비용·펀딩을 뺀 수익률, mae = 보유 중 최대 역행(음수), bars = 보유한 체결 봉 수.
#[derive(Clone, Debug, PartialEq)]
pub struct Trade { pub side: i8, pub entry_t: f64, pub exit_t: f64, pub entry: f64, pub exit: f64, pub reason: &'static str, pub ret: f64, pub bars: usize, pub mae: f64 }
/// equity = 보유 중 봉마다 평가 + 청산, realized = 청산만. (초, 자본)
#[derive(Clone, Debug)]
pub struct Run { pub trades: Vec<Trade>, pub equity: Vec<(f64, f64)>, pub realized: Vec<(f64, f64)>, pub years: f64, pub exposure: f64 }
#[derive(Clone, Debug, PartialEq)]
pub struct Stats { pub apr: f64, pub total: f64, pub mdd_realized: f64, pub mdd_mtm: f64, pub calmar: f64, pub sharpe: f64, pub sortino: f64, pub win: f64, pub trades: usize, pub avg: f64, pub exposure: f64 }

/// 체결 봉 e 의 시가에 들어갔을 때의 한 거래: (진입 자리, 청산 자리, 청산가, 이유, 최대 역행). 들어갈 수 없으면 None.
pub fn one(b: &Bars, out: &[bool], e: usize, side: i8, r: &Rules) -> Option<(usize, usize, f64, &'static str, f64)> {
    let (n, d) = (b.t.len(), side as f64);
    let i = (e..n).find(|i| !b.o[*i].is_nan())?;                                  // 거래소가 쉰 시간이면 다시 연 첫 시가
    let (p, due) = (b.o[i], if r.hold > 0 { e + r.hold } else { usize::MAX });
    if due <= i { return None }
    let (sl, tp) = (p * (1.0 - d * r.stop), p * (1.0 + d * r.take));
    let past = |x: f64, line: f64, up: bool| if up { x >= line } else { x <= line };
    let slip = |x: f64| x * (1.0 - d * r.stop_slip);
    let (mut mae, mut called, mut last) = (0.0f64, false, i);
    for j in i..n {
        called |= j > i && out.get(j) == Some(&true);
        if b.o[j].is_nan() { continue }
        let at_open = if j >= due { Some("time_stop") } else if called { Some("signal_exit") } else { None };
        let back = |mae: f64, x: f64| mae.min(d * (x / p - 1.0));
        if let (true, Some(why)) = (r.open_first, at_open) { return Some((i, j, b.o[j], why, back(mae, b.o[j]))) }
        let (worst, best) = if side > 0 { (b.l[j], b.h[j]) } else { (b.h[j], b.l[j]) };
        if r.stop > 0.0 && past(worst, sl, side < 0) {                            // 같은 봉에 익절도 닿았으면 손절로 본다(순서를 모른다)
            let x = slip(if r.open_first && past(b.o[j], sl, side < 0) { b.o[j] } else { sl });
            return Some((i, j, x, "disaster_sl", back(back(mae, worst), x)));
        }
        if r.take > 0.0 && past(best, tp, side > 0) { return Some((i, j, tp, "take_profit", back(mae, worst))) }
        if let Some(why) = at_open { return Some((i, j, b.o[j], why, back(mae, b.o[j]))) }
        mae = back(mae, worst);
        last = j;
    }
    (!r.whole).then(|| (i, last, b.c[last], "eod", mae))
}

/// 신호 → 체결 봉 자리마다의 (진입 방향, 청산). late = 신호 봉 몇 개 늦게.
fn place(s: &Sym, g: &Signals, late: usize) -> Res<(Vec<i8>, Vec<bool>)> {
    let n = s.path.t.len();
    if g.dir.len() != s.sig.t.len() || !(g.exit.is_empty() || g.exit.len() == g.dir.len()) { return Err(format!("신호 {}·청산 {} 개가 봉 {} 개와 다름", g.dir.len(), g.exit.len(), s.sig.t.len())) }
    let (mut dir, mut out) = (vec![0; n], vec![false; if g.exit.is_empty() { 0 } else { n }]);
    for (k, x) in s.next.iter().enumerate() {
        let at = x + late * s.per;
        if at >= n { continue }
        if !(-1..=1).contains(&g.dir[k]) { return Err(format!("신호는 -1·0·1 이어야 한다({})", g.dir[k])) }
        dir[at] = g.dir[k];
        if let Some(x) = g.exit.get(k) { out[at] = *x }
    }
    Ok((dir, out))
}

/// 한 종목을 겹침 없이 차례로. cost = 왕복 비용 비율, start = 이 시각(초)부터 들어간다.
pub fn simulate(s: &Sym, g: &Signals, r: &Rules, cost: f64, late: usize, start: f64) -> Res<Run> {
    if !(cost > 0.0 && cost < 1.0) { return Err(format!("비용은 0 보다 커야 한다({cost})")) }
    if !g.stop.is_empty() { return Err(g.stop.clone()) }
    let (b, n) = (&s.path, s.path.t.len());
    let from = b.t.partition_point(|t| *t < start);
    if n - from < 2 { return Err(format!("시작 뒤 봉이 {}개뿐", n - from)) }
    let mut cap = INIT;
    let mut run = Run { trades: vec![], equity: vec![(b.t[from], cap)], realized: vec![(b.t[from], cap)], years: ((b.t[n - 1] - b.t[from]) / YEAR).max(1e-6), exposure: 0.0 };
    let mut held = 0usize;
    // 거래 하나를 장부에: (방향, 진입 자리, 진입가) → (청산 자리, 청산가, 이유, 최대 역행). 남은 자본을 돌려준다.
    let mut book = |run: &mut Run, cap: f64, (side, i, p): (i8, usize, f64), (j, x, reason, mae): (usize, f64, &'static str, f64)| {
        let d = side as f64;
        let net = |x: f64, k: usize| d * (x / p - 1.0) - d * (s.acc[k] - s.acc[i]) - cost;
        let marks = if reason == "eod" { i..j + 1 } else { i..j };
        for k in marks.filter(|k| !b.c[*k].is_nan()) { run.equity.push((b.t[k], (cap * (1.0 + net(b.c[k], k))).max(0.0))); held += 1 }
        let gone = r.stop == 0.0 && mae <= -1.0;                                  // 손절 없는 숏이 두 배로 오름 = 그 자리에서 청산당한다(되돌아와도 못 번다)
        let (ret, reason) = if gone { (-1.0, "liquidated") } else { (net(x, j), reason) };
        let cap = (cap * (1.0 + ret)).max(0.0);
        run.trades.push(Trade { side, entry_t: b.t[i], exit_t: b.t[j], entry: p, exit: x, reason, ret, bars: j - i, mae });
        run.equity.push((b.t[j], cap));
        run.realized.push((b.t[j], cap));
        cap
    };
    if let Some(f) = &g.fills {
        if !r.path.is_empty() || r.hold > 0 || r.stop > 0.0 || r.take > 0.0 || !g.dir.is_empty() || !g.exit.is_empty() { return Err("스스로 체결하는 신호에는 청산 규칙을 덧대지 않는다".into()) }
        let mut free = 0;
        for f in f {
            if f.entry.0 < free || f.exit.is_some_and(|x| x.0 < f.entry.0) || f.side.abs() != 1 || !(f.entry.1 > 0.0) { return Err(format!("거래가 겹치거나 뒤집힘: {f:?}")) }
            free = f.exit.map_or(n, |x| x.0);
            let i = f.entry.0 + late;
            if i >= n || b.t[i] < start { continue }
            // 늦게 들어가는 쪽은 한 봉 뒤 시가에 사고판다
            let p = if late == 0 { f.entry.1 } else { b.o[i] };
            let (j, x, why) = match f.exit { Some((j, x)) if j + late < n => (j + late, if late == 0 { x } else { b.o[j + late] }, "script"), _ => (n - 1, b.c[n - 1], "eod") };
            let d = f.side as f64;
            let mae = (i..j).map(|k| if d > 0.0 { b.l[k] } else { b.h[k] }).chain([x]).map(|x| d * (x / p - 1.0)).fold(0.0, f64::min);
            cap = book(&mut run, cap, (f.side, i, p), (j, x, why, mae));
            if cap <= 0.0 { break }
        }
        run.exposure = held as f64 / (n - from) as f64;
        return Ok(run);
    }
    let (dir, out) = place(s, g, late)?;
    let mut e = from;
    while e < n {
        let short = r.whole && e + s.per * (1 - late.min(1)) + r.hold >= n;      // 한 봉 늦은 쪽과 같은 신호를 쓰게 — 늦지 않은 쪽도 한 봉 더 여유를 본다
        let Some((i, j, x, reason, mae)) = (dir[e] != 0 && !short).then(|| one(b, &out, e, dir[e], r)).flatten() else { e += 1; continue };
        cap = book(&mut run, cap, (dir[e], i, b.o[i]), (j, x, reason, mae));
        if cap == 0.0 { break }                                                  // 파산 — 음수 자본으로 이어 가면 다음 큰 손실이 이익이 된다
        e = if r.lock { e + r.hold.max(1) } else { j + 1 };
    }
    run.exposure = held as f64 / (n - from) as f64;
    Ok(run)
}

/// 종목마다 같은 돈으로 따로 굴린 것을 더한다. 하나면 그대로.
pub fn pool(runs: &[Run]) -> Run {
    if let [one] = runs { return one.clone() }
    let sum = |f: fn(&Run) -> &Vec<(f64, f64)>| {
        let mut at: Vec<f64> = runs.iter().flat_map(|r| f(r).iter().map(|x| x.0)).collect();
        at.sort_by(f64::total_cmp);
        at.dedup();
        let mut pos: Vec<(usize, f64)> = vec![(0, INIT); runs.len()];
        at.into_iter().map(|t| {
            for (p, r) in pos.iter_mut().zip(runs) { while f(r).get(p.0).is_some_and(|x| x.0 <= t) { *p = (p.0 + 1, f(r)[p.0].1) } }
            (t, pos.iter().map(|p| p.1).sum::<f64>() / runs.len() as f64)
        }).collect::<Vec<_>>()
    };
    let (equity, realized) = (sum(|r| &r.equity), sum(|r| &r.realized));
    let mut trades: Vec<Trade> = runs.iter().flat_map(|r| r.trades.clone()).collect();
    trades.sort_by(|a, b| a.exit_t.total_cmp(&b.exit_t));
    Run { trades, equity, realized, years: runs.iter().map(|r| r.years).fold(0.0, f64::max), exposure: runs.iter().map(|r| r.exposure).sum::<f64>() / runs.len() as f64 }
}

fn drawdown(v: &[(f64, f64)]) -> f64 {
    let (mut top, mut low) = (f64::MIN, 0.0f64);
    for x in v { top = top.max(x.1); if top > 0.0 { low = low.min((x.1 - top) / top) } }
    low
}
/// (샤프, 소르티노). 점이 모자라거나 흔들림이 없으면 0.
fn ratios(v: &[(f64, f64)], years: f64) -> (f64, f64) {
    let r: Vec<f64> = v.windows(2).filter(|w| w[0].1 > 0.0).map(|w| w[1].1 / w[0].1 - 1.0).collect();
    if v.len() < 3 || r.len() < 2 { return (0.0, 0.0) }
    let n = r.len() as f64;
    let mean = r.iter().sum::<f64>() / n;
    let (sd, down) = ((r.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt(), (r.iter().filter(|x| **x < 0.0).map(|x| x * x).sum::<f64>() / n).sqrt());
    let per = |x: f64| if x < 1e-12 { 0.0 } else { mean / x * (n / years).sqrt() };
    (per(sd), per(down))
}
/// 지표. 비율은 %(승률·평균 포함), 노출은 0~1.
pub fn stats(r: &Run) -> Stats {
    let end = r.equity.last().map_or(INIT, |x| x.1);
    let n = r.trades.len();
    let apr = if end > 0.0 { ((end / INIT).powf(1.0 / r.years) - 1.0) * 100.0 } else { -100.0 };
    let (mdd_mtm, (sharpe, sortino)) = (drawdown(&r.equity) * 100.0, ratios(&r.equity, r.years));
    let share = |x: f64| if n > 0 { 100.0 * x / n as f64 } else { 0.0 };
    Stats { apr, total: (end / INIT - 1.0) * 100.0, mdd_realized: drawdown(&r.realized) * 100.0, mdd_mtm, calmar: if mdd_mtm.abs() > 1e-9 { apr / mdd_mtm.abs() } else { 0.0 }, sharpe, sortino,
            win: share(r.trades.iter().filter(|t| t.ret > 0.0).count() as f64), trades: n, avg: share(r.trades.iter().map(|t| t.ret).sum()), exposure: r.exposure }
}
