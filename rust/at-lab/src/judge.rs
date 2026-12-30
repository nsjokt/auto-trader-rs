//! 승격 판정(M104.2) — 후보의 한 벌을 축마다 재고 합격·불합격·모름을 적는다. 판정까지만: 설정·대기 목록·원장에 쓰지 않는다.
//! 문턱 = 옛 validate_candidate·strategy_promotion(적힌 곳 '도구') 과 스킬 strategy-validation('스킬'). 둘이 다르면 고르지 않고 두 줄 다 넘어야 한다.
use crate::candidates::{find, Candidate, Set};
use crate::data::{load, Bars, No, Sym};
use crate::matrix::{self, spread, Ask, State};
use crate::sim::{pool, simulate, stats, Run, Signals, INIT};
use crate::Res;
use at_engines::spec::{days, iso_day};
use at_ops::settle::{strategies, trade};
use at_ops::text::meta;
use at_runtime::replay::{iso_naive, parse_iso};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const DAY: f64 = 86400.0;
const MIN_TRADES: usize = 20;
const MIN_BARS: usize = 260;
/// 수수료 위에 얹는 왕복 미끄러짐: 보통 · 도구의 압박 · 스킬의 '현실 비용' 위 끝(한쪽 0.3%).
const SLIP: [f64; 3] = [0.002, 0.004, 0.006];
const PLACEBOS: usize = 1000;
const SEED: u64 = 52;

/// 한 축. ok = None 은 모름(재지 못함) — 합격이 아니다.
#[derive(Clone, Debug)]
pub struct Axis { pub name: &'static str, pub value: String, pub rule: String, pub from: &'static str, pub ok: Option<bool> }
/// 운영 엔진 하나의 자본 곡선(초, 자본). mark = 보유 중 평가까지(일봉이 없으면 None), end = 결산이 끝난 시각.
#[derive(Clone, Debug)]
pub struct Op { pub name: String, pub real: Vec<(f64, f64)>, pub mark: Option<Vec<(f64, f64)>>, pub end: f64 }

/// 떨어져도 불합격이 아니라 사람이 보는 '주의' 인 축(12-27 사용자 결정 30) — an engine on paper today does not reach 20 trades either.
const CARE: &str = "집중도(20건)";
pub fn word(a: &Axis) -> &'static str { match a.ok { Some(true) => "pass", Some(false) if a.name == CARE => "caution", Some(false) => "fail", None => "모름" } }
/// 합격이 아니면 등록하지 않는다. 주의 = 다른 축은 다 넘었다 → 사용자에게 묻는다.
pub fn verdict(l: &[Axis]) -> &'static str {
    ["fail", "모름", "caution"].into_iter().find(|w| l.iter().any(|a| word(a) == *w)).unwrap_or(if l.is_empty() { "모름" } else { "pass" })
}
/// 편측 수수료(엔진 명세의 값, 선물은 비싼 쪽).
pub fn fee(venue: &str, market: &str) -> f64 { if (venue, market) == ("binance", "spot") { 0.001 } else { 0.0005 } }

fn sum(v: impl Iterator<Item = f64>) -> f64 { v.sum::<f64>() * 100.0 }
fn date(t: f64) -> String { iso_day((t / DAY).floor() as i64) }

/// 시간 쏠림 T1~T6. pnl = (청산 시각, 손익), 달력의 해·달을 첫 청산부터 마지막 청산까지 다 센다(거래 없는 달은 연속 손실을 끊는다).
pub fn time_axes(pnl: &[(f64, f64)], seed: f64) -> Vec<Axis> {
    let mut by: BTreeMap<(i32, i32), f64> = BTreeMap::new();
    for (t, p) in pnl { let d = date(*t); *by.entry((d[..4].parse().unwrap_or(0), d[5..7].parse().unwrap_or(0))).or_default() += p }      // iso_day 가 만든 글자라 늘 읽힌다
    let axis = |name, value, rule: &str, ok| Axis { name, value, rule: rule.into(), from: "도구·스킬", ok };
    let (Some(a), Some(z)) = (by.keys().next().copied(), by.keys().next_back().copied()) else { return ["T1", "T2", "T3", "T4", "T5", "T6"].map(|n| axis(n, "거래 없음".into(), "", None)).into() };
    let year: Vec<f64> = (a.0..=z.0).map(|y| by.range((y, 0)..(y + 1, 0)).map(|x| x.1).sum()).collect();
    let (n, all, best) = (year.len(), year.iter().sum::<f64>(), year.iter().fold(f64::MIN, |m, x| m.max(*x)));
    let (mut cap, mut worst, mut run, mut most, mut at) = (seed, 0.0f64, 0, 0, a);
    while at <= z {
        let p = by.get(&at).copied().unwrap_or(0.0);
        worst = worst.min(if cap > 0.0 { p / cap } else { f64::MIN });
        run = if p < 0.0 { run + 1 } else { 0 };
        most = most.max(run);
        cap += p;
        at = if at.1 == 12 { (at.0 + 1, 1) } else { (at.0, at.1 + 1) };
    }
    let lost = year.iter().filter(|x| **x < 0.0).count();
    let rest = if n > 1 { (all - best) / seed / (n - 1) as f64 } else { f64::MIN };
    let long = n >= 4;                                                           // 해가 모자라면 T1~T5 는 불통과가 아니라 보류 — 어느 쪽도 합격은 아니다
    let hold = |x: bool| long.then_some(x);
    vec![axis("T1 가장 좋은 해의 몫", if all > 0.0 { format!("{:.0}%", best / all * 100.0) } else { "번 돈이 없음".into() }, "≤ 50%", hold(all > 0.0 && best / all <= 0.5)),
        axis("T2 그해를 뺀 연 수익", if n > 1 { format!("{:+.1}%", rest * 100.0) } else { "한 해뿐".into() }, "> 3%", hold(rest > 0.03)),
        axis("T3 잃은 해", format!("{lost}/{n}"), "≤ 1/3", hold(lost * 3 <= n)),
        axis("T4 가장 나쁜 달", format!("{:+.1}%", worst * 100.0), "> -15%", hold(worst > -0.15)),
        axis("T5 이어서 잃은 달", most.to_string(), "≤ 6", hold(most <= 6)),
        axis("T6 달력 연도 수", n.to_string(), "≥ 4 (모자라면 T1~T5 보류)", long.then_some(true))]
}

/// 앞날을 본 봉: 봉을 k 까지만 준 신호와 전부 준 신호가 다른 (수, 첫 자리).
pub fn looks_ahead(signal: fn(&Bars, &[f64; 4]) -> Signals, b: &Bars, p: &[f64; 4], workers: usize) -> (usize, Option<usize>) {
    let (n, all) = (b.t.len(), signal(b, p));
    let step = (n / (workers.max(1) * 8)).max(1);
    let jobs: Vec<usize> = (0..n).step_by(step).collect();
    let bad: Vec<usize> = spread("앞날 보기 검사", workers, &jobs, |a| {
        let mut x = b.clone();
        x.cut(*a);
        (*a..(a + step).min(n)).filter(|k| {
            x.push(b.t[*k], b.row(*k));
            x.rate.extend(b.rate.get(*k));
            let g = signal(&x, p);
            g.fills.is_none() && g.dir.len() != k + 1 || g.dir.last() != all.dir.get(*k) || g.exit.get(*k) != all.exit.get(*k)
                || g.stop != all.stop || [&g, &all].map(|g| g.fills.as_ref().map(|f| f.iter().filter_map(|f| f.upto(*k)).collect::<Vec<_>>())).windows(2).any(|w| w[0] != w[1])
        }).collect::<Vec<_>>()
    }).concat();
    (bad.len(), bad.first().copied())
}

/// 위약: 전 종목의 거래 일정을 한 번에 같은 만큼 돌려(방향·보유 봉 수 그대로) 시가에 사고 시가에 판다. 실제 평균 이상인 몫 p.
pub fn placebo(syms: &[(String, Sym)], runs: &[Run], cost: f64) -> Option<f64> {
    let n: usize = runs.iter().map(|r| r.trades.len()).sum();
    let real = runs.iter().flat_map(|r| &r.trades).map(|t| t.ret).sum::<f64>() / n as f64;
    if !real.is_finite() { return None }
    let coins: Vec<(Vec<f64>, &Sym, usize)> = syms.iter().map(|(_, s)| {
        let mut o = s.path.o.clone();
        for i in (0..o.len() - 1).rev() { if o[i].is_nan() { o[i] = o[i + 1] } }   // 쉰 시간이면 다시 연 첫 시가
        (o, s, s.path.t.partition_point(|t| *t < s.span().0))
    }).collect();
    // 한 바퀴를 다 돌아 제자리로 오는 만큼은 뽑지 않는다(실제 거래가 자기 위약이 된다)
    let short = coins.iter().map(|c| c.0.len() - c.2).min()?.saturating_sub(runs.iter().flat_map(|r| &r.trades).map(|t| t.bars).max()?.max(1)).max(2);
    let mut seed = SEED;
    let mut roll = || { seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15); let z = (seed ^ (seed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9); let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB); 1 + ((z ^ (z >> 31)) % (short as u64 - 1)) as usize };
    let hit = (0..PLACEBOS).filter(|_| {
        let u = roll();
        let total: f64 = coins.iter().zip(runs).flat_map(|((o, s, from), r)| r.trades.iter().map(move |t| {
            let long = t.bars.max(1);
            let i = from + (s.path.t.partition_point(|x| *x < t.entry_t) - from + u) % (o.len() - from - long).max(1);
            t.side as f64 * (o[i + long] / o[i] - 1.0 - (s.acc[i + long] - s.acc[i])) - cost
        })).sum();
        total / n as f64 >= real
    }).count();
    Some((1 + hit) as f64 / (1 + PLACEBOS) as f64)
}

/// 곡선 → [a, z] 의 날마다 마지막 값(빈 날은 앞 값, 시작 전은 첫 값).
fn daily(c: &[(f64, f64)], a: i64, z: i64) -> Vec<f64> { (a..=z).map(|d| c[c.partition_point(|x| x.0 < (d + 1) as f64 * DAY).max(1) - 1].1).collect() }
/// 두 곡선의 일별 수익 상관. 겹치는 날이 30 에 못 미치거나 한쪽이 움직이지 않으면 모름.
pub fn corr(x: &[(f64, f64)], y: &[(f64, f64)], end: f64) -> Option<f64> {
    let day = |t: f64| (t / DAY).floor() as i64;
    let (a, z) = (day(x.first()?.0.max(y.first()?.0)), day(x.last()?.0.min(end - 1.0)));
    let r = |c: &[(f64, f64)]| -> Vec<f64> { daily(c, a, z).windows(2).map(|w| w[1] / w[0] - 1.0).collect() };
    let (x, y) = (r(x), r(y));
    if x.len() < 30 { return None }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let (mx, my) = (mean(&x), mean(&y));
    let (xy, xx, yy) = x.iter().zip(&y).fold((0.0, 0.0, 0.0), |s, (a, b)| (s.0 + (a - mx) * (b - my), s.1 + (a - mx).powi(2), s.2 + (b - my).powi(2)));
    Some(xy / (xx * yy).sqrt()).filter(|c| c.is_finite())
}

/// 결산 거래 행들 → 엔진마다의 자본 곡선. price = 종목의 날 → 종가(일봉이 없으면 None).
pub fn ops(rows: &[Value], end: f64, mut price: impl FnMut(&str, &str, &str) -> Res<Option<BTreeMap<i64, f64>>>) -> Res<Vec<Op>> {
    let mut by: BTreeMap<String, Vec<(at_ops::settle::Trade, &Value)>> = BTreeMap::new();
    for r in rows { let t = trade(r)?; by.entry(t.engine.clone()).or_default().push((t, r)) }
    by.into_iter().map(|(name, mut l)| {
        l.sort_by_key(|x| x.0.closed);
        let cap = l[0].1["capital_after"].as_f64().ok_or_else(|| format!("{name}: 거래에 capital_after 없음"))? - l[0].0.pnl;
        let open = l.iter().map(|x| x.0.opened).min().unwrap_or(l[0].0.opened) as f64 / 1e6;      // l 은 비지 않는다
        let mut now = cap;
        let real: Vec<(f64, f64)> = std::iter::once((open, cap)).chain(l.iter().map(|x| { now += x.0.pnl; (x.0.closed as f64 / 1e6, now) })).collect();
        if !real.iter().all(|x| x.1.is_finite() && x.1 > 0.0) { return Err(format!("{name}: 자본이 0 이하이거나 수가 아님")) }
        let mut held: Option<BTreeMap<i64, f64>> = Some(BTreeMap::new());                          // 날마다 들고 있는 것들의 평가 손익
        for (t, r) in &l {
            let m = match &r["metadata"] { Value::String(s) => meta(s)?, Value::Object(m) => m.clone(), _ => return Err(format!("{name}: 거래에 metadata 없음")) };
            let at = r["instrument_id"].as_str().and_then(|s| Some((s.split_once(':')?.0.to_lowercase(), s.rsplit_once('.')?.1.to_lowercase())));
            let side = m.get("side").or(m.get("direction")).and_then(Value::as_str).and_then(|s| match s { "long" => Some(1.0), "short" => Some(-1.0), _ => None });
            let close = match &at { Some((v, k)) => price(v, k, &t.symbol)?, None => None };
            let (Some(add), Some(c), Some(side), Some(p)) = (held.as_mut(), close, side, m.get("entry_price").and_then(Value::as_f64)) else { held = None; break };
            for d in t.opened.div_euclid(DAY as i64 * 1_000_000)..t.closed.div_euclid(DAY as i64 * 1_000_000) {
                if let Some(c) = c.range(..=d).next_back() { *add.entry(d).or_default() += t.size * side * (c.1 / p - 1.0) }
            }
        }
        let mark = held.map(|h| {
            let (a, z) = ((open / DAY).floor() as i64, (end / DAY).floor() as i64);
            daily(&real, a, z).iter().zip(a..).map(|(v, d)| (d as f64 * DAY, v + h.get(&d).unwrap_or(&0.0))).collect()
        });
        Ok(Op { name, real, mark, end })
    }).collect()
}

/// 한 벌의 모든 축. venues = (거래소, 같은 기간의 칼마 — 못 쟀으면 None), 첫째가 운영할 거래소. limit = 운영과의 상관 상한.
pub fn axes(c: &Candidate, set: &Set, syms: &[(String, Sym)], fee: f64, venues: &[(String, Option<f64>)], ops: &[Op], limit: f64, workers: usize) -> Res<Vec<Axis>> {
    let mut out: Vec<Axis> = vec![];
    let sigs: Vec<Signals> = syms.iter().map(|(_, s)| (c.signal)(&s.sig, &set.p)).collect();
    let play = |slip: f64, late: usize| syms.iter().zip(&sigs).map(|((b, s), g)| simulate(s, g, &set.rules, 2.0 * fee + slip, late, s.span().0).map_err(|e| format!("{b}: {e}"))).collect::<Res<Vec<Run>>>();
    let (runs, again) = (play(SLIP[0], 0)?, { let g: Vec<Signals> = syms.iter().map(|(_, s)| (c.signal)(&s.sig, &set.p)).collect(); syms.iter().zip(&g).map(|((_, s), g)| simulate(s, g, &set.rules, 2.0 * fee + SLIP[0], 0, s.span().0)).collect::<Res<Vec<_>>>()? });
    let all = pool(&runs);
    let t = &all.trades;
    let (n, bars) = (t.len(), syms.iter().map(|x| x.1.sig.t.len()).min().unwrap_or(0));
    let enough = n >= MIN_TRADES && bars >= MIN_BARS;
    out.push(Axis { name: "표본", value: format!("거래 {n} · 봉 {bars}"), rule: format!("거래 ≥ {MIN_TRADES}, 봉 ≥ {MIN_BARS}"), from: "도구", ok: Some(enough) });
    // 표본이 모자라면 나머지는 재지 않는다 — 몇 건의 우연을 합격으로 적지 않는다
    let mut put = |name, value: String, rule: &str, from, ok: Option<bool>| out.push(Axis { name, value: if enough { value } else { "표본이 모자라 재지 않음".into() }, rule: rule.into(), from, ok: ok.filter(|_| enough) });

    let end = |r: &[Run]| r.iter().map(|x| x.equity.last().map_or(INIT, |e| e.1)).collect::<Vec<_>>();
    put("재현", "같은 입력으로 두 번".into(), "마지막 자본의 차 < 0.000001", "도구", Some(end(&runs).iter().zip(end(&again)).all(|(a, b)| (a - b).abs() < 1e-6)));
    let hard = play(SLIP[2], 0)?;
    let broke = runs.iter().chain(&hard).zip(syms.iter().chain(syms)).filter(|(r, _)| r.realized.last().is_some_and(|x| x.1 <= 0.0)).map(|x| x.1.0.as_str()).collect::<BTreeSet<_>>();
    put("파산 없음", if broke.is_empty() { "없음".into() } else { broke.iter().copied().collect::<Vec<_>>().join(" ") }, "어느 종목도 자본이 0 이 되지 않음", "보강", Some(broke.is_empty()));
    let total = |r: &[Run]| sum(r.iter().flat_map(|x| &x.trades).map(|t| t.ret));
    let pct = |x: f64| format!("{x:+.1}%");
    for (r, name, rule, from) in [(play(SLIP[1], 0)?, "슬리피지(왕복 0.4%)", "거래 수익률 합 > 0", "도구"), (hard, "슬리피지(한쪽 0.3%)", "거래 수익률 합 > 0", "스킬")] { let x = total(&r); put(name, format!("{} (보통 {})", pct(x), pct(total(&runs))), rule, from, Some(x > 0.0)) }
    let late = stats(&pool(&play(SLIP[0], 1)?)).apr;
    put("한 봉 늦게 들어가기", format!("연 {}", pct(late)), "연 수익 > 0", "행렬", Some(late > 0.0));

    let (last, stop) = (t.last().map_or(0.0, |x| x.exit_t), syms.iter().map(|x| x.1.span().1).fold(f64::MIN, f64::max));
    for (name, from, at) in [("최근 2년(마지막 청산부터)", "도구", last), ("최근 2년(자료 끝부터)", "스킬", stop)] {
        let v: Vec<f64> = t.iter().filter(|x| x.exit_t >= at - 730.0 * DAY).map(|x| x.ret).collect();
        let x = sum(v.iter().copied());
        put(name, if v.is_empty() { "거래 없음".into() } else { format!("{} ({}건, {} 부터)", pct(x), v.len(), date(at - 730.0 * DAY)) }, "수익률 합 > 0(끝에 든 것은 평가해서 포함)", from, (!v.is_empty()).then_some(x > 0.0));
    }
    let mut best: Vec<f64> = t.iter().map(|x| x.ret).collect();
    best.sort_by(|a, b| b.total_cmp(a));
    for (name, k, from) in [("집중도(10%, 많아야 10건)", (0.1 * n as f64).round_ties_even().clamp(1.0, 10.0) as usize, "도구"), ("집중도(20건)", 20, "스킬")] {
        let x = sum(best.iter().skip(k).copied());
        put(name, if n > k { format!("{} (가장 좋은 {k}건을 뺌, 전체 {})", pct(x), pct(total(&runs))) } else { "빼면 남는 거래가 없음".into() }, "나머지 수익률 합 > 0", from, (n > k).then_some(x > 0.0));
    }
    let lost: Vec<f64> = t.iter().map(|x| x.ret).filter(|x| *x < 0.0).collect();
    let r = if lost.is_empty() { 0.02 } else { -lost.iter().sum::<f64>() / lost.len() as f64 };
    let left = total(&runs) - 100.0 * r * ((0.05 * n as f64) as usize).max(1) as f64;
    put("생존자", format!("{} ({})", pct(left), if total(&runs) > 0.0 { format!("거래의 {:.0}% 가 더 상장 폐지돼야 본전", total(&runs) / n as f64 / r) } else { "이미 손실".into() }), "거래의 5% 만큼 평균 손실을 더 넣어도 합 > 0", "도구", Some(left > 0.0));
    let mut year: BTreeMap<String, f64> = BTreeMap::new();
    for x in t { *year.entry(date(x.exit_t)[..4].into()).or_default() += x.ret }
    let won = year.values().filter(|x| **x > 0.0).count();
    put("국면(연도)", format!("번 해 {won}/{}", year.len()), "연도 ≥ 3, 번 해 ≥ 70%", "도구", Some(year.len() >= 3 && won as f64 / year.len() as f64 >= 0.7));

    let (yes, none) = (venues.iter().skip(1).filter(|v| v.1.is_some_and(|x| x > 0.0)).count(), venues.iter().skip(1).filter(|v| v.1.is_none()).count());
    let rest = venues.len().saturating_sub(1);
    let same = match venues.first().and_then(|v| v.1) { _ if rest == 0 => None, None => None, Some(x) if !(x > 0.0) => Some(false), _ if yes * 2 > rest => Some(true), _ if (yes + none) * 2 <= rest => Some(false), _ => None };
    put("거래소 일관성", venues.iter().map(|(v, x)| format!("{v} {}", x.map_or("모름".into(), |x| format!("{x:.2}")))).collect::<Vec<_>>().join(" · "), "같은 기간 칼마: 운영할 거래소 > 0, 다른 거래소 과반 > 0", "스킬", same);
    let pnl: Vec<(f64, f64)> = runs.iter().flat_map(|r| r.realized.windows(2).map(|w| (w[1].0, (w[1].1 - w[0].1) / runs.len() as f64))).collect();
    for a in time_axes(&pnl, INIT) { put(a.name, a.value, &a.rule, a.from, a.ok) }

    let near: Vec<(f64, String, bool)> = ops.iter().map(|o| {
        let (r, m) = (corr(&all.realized, &o.real, o.end), o.mark.as_ref().map(|m| corr(&all.equity, m, o.end)));
        let say = |x: Option<f64>| x.map_or("모름".into(), |x| format!("{x:+.2}"));
        (r.unwrap_or(0.0).abs().max(m.flatten().unwrap_or(0.0).abs()), format!("{} 실현 {} · 평가 {}", o.name, say(r), m.map_or("없음(일봉 없음)".into(), say)), r.is_some() && m != Some(None))      // 모르는 쪽의 0 은 셋째 칸이 막는다
    }).collect();
    let top = near.iter().max_by(|a, b| a.0.total_cmp(&b.0));
    let ok = match top { None => None, Some(x) if x.0 >= limit => Some(false), _ => near.iter().all(|x| x.2).then_some(true) };
    put("운영과의 상관", top.map_or("결산 거래 없음".into(), |x| format!("{:.2} ({}){}", x.0, x.1, near.iter().filter(|x| !x.2).map(|x| format!(" / 모름: {}", x.1)).collect::<String>())), &format!("일별 수익의 상관(절댓값) < {limit}, 실현·평가 둘 다"), "도구", ok);
    let (p, bar) = (if enough { placebo(syms, &runs, 2.0 * fee + SLIP[0]) } else { None }, 0.05 / c.sets.len() as f64);
    put("위약", p.map_or("모름".into(), |p| format!("p {p:.4} (무작위 {PLACEBOS}번, 씨앗 {SEED})")), &format!("p < {bar:.4} (0.05 ÷ 매개변수 벌 {})", c.sets.len()), "등록 문서", p.map(|p| p < bar));

    // 아래 둘은 거래 수와 상관없이 본다
    let ahead: Vec<String> = syms.iter().filter_map(|(b, s)| { let (n, k) = looks_ahead(c.signal, &s.sig, &set.p, workers); k.map(|k| format!("{b} {n}봉(처음 {})", iso_naive((s.sig.t[k] * 1e6) as i64))) }).collect();
    out.push(Axis { name: "미래 참조", value: if ahead.is_empty() { "봉마다 같음".into() } else { ahead.join(" · ") }, rule: "봉을 거기까지만 준 신호 = 전부 준 신호".into(), from: "도구", ok: Some(ahead.is_empty()) });
    let r = &set.rules;
    let why: Vec<&str> = [(!r.open_first, "손절선을 넘어 시작한 봉도 손절가에 체결(open_first 꺼짐)"), (r.stop_slip <= 0.0, "손절이 미끄러지지 않음(stop_slip 0)")].iter().filter(|x| r.stop > 0.0 && x.0).map(|x| x.1).collect();
    // 스스로 체결하는 스크립트: 봉 안에서 닫은 거래는 선 그대로 체결된 것이다(미끄러짐 0)
    let inside: usize = sigs.iter().map(|g| g.inside).sum();
    let why = if inside > 0 { vec!["스크립트가 봉 안의 선 그대로 체결(미끄러짐 0)"] } else { why };
    out.push(Axis { name: "체결 가정", value: if r.stop <= 0.0 && inside == 0 { "손절 없음".into() } else if why.is_empty() { format!("시가부터 봄 · 손절 미끄러짐 {:.1}%", r.stop_slip * 100.0) } else { why.join(" · ") }, rule: "손절이 낙관적으로 체결되지 않음".into(), from: "보강", ok: Some(why.is_empty()) });
    Ok(out)
}

/// 켜진 운영 전략 전부의 결산 결과를 읽는다. 하나라도 없거나 비면 오류 — 빠진 전략과의 상관을 '낮음' 으로 적지 않는다.
/// own = the candidate: a strategy file already on paper is not compared with itself.
fn settled(cfg: &Value, data: &Path, dir: &Path, now: f64, own: &str) -> Res<Vec<Op>> {
    let (mut coins, stocks) = strategies(cfg)?;
    coins.retain(|s| *s != own);
    let read = |f: String| -> Res<Value> { let p = dir.join(f); serde_json::from_str(&std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?).map_err(|e| format!("{}: {e}", p.display())) };
    let (mut out, mut seen): (Vec<Op>, BTreeMap<String, Option<BTreeMap<i64, f64>>>) = (vec![], BTreeMap::new());
    for s in coins {
        let d = read(format!("{s}.json"))?;
        let rows = d["trades"].as_array().filter(|r| !r.is_empty()).ok_or_else(|| format!("{s}: 결산 거래가 없음"))?;
        let end = parse_iso(d["end"].as_str().ok_or_else(|| format!("{s}: 결산이 끝난 시각 없음"))?)? as f64 / 1e6;
        out.extend(ops(rows, end, |v, m, b| {
            let k = format!("{v}/{m}/{b}");
            if !seen.contains_key(&k) {
                let c = match load(data, (v, m, b), "1d", "", now) { Ok(s) => Some(s.sig.t.iter().zip(&s.sig.c).map(|x| ((x.0 / DAY) as i64, *x.1)).collect()), Err(No::Bad(e)) => return Err(e), Err(No::Missing(_) | No::NotFor(_)) => None };      // 일봉이 없는 종목 = 실현 손익으로만 견주고 그렇게 적는다
                seen.insert(k.clone(), c);
            }
            Ok(seen[&k].clone())
        })?);
    }
    for s in stocks {
        let c = read(format!("eq_{s}.json"))?["equity_curve"].as_array().ok_or_else(|| format!("{s}: 자본 곡선 없음"))?.iter().map(|p| Ok((days(p[0].as_str().unwrap_or(""))? as f64 * DAY, p[1].as_f64().filter(|x| *x > 0.0).ok_or_else(|| format!("{s}: 자본이 이상함 {p}"))?))).collect::<Res<Vec<(f64, f64)>>>()?;
        let end = c.last().ok_or_else(|| format!("{s}: 자본 곡선이 비었음"))?.0 + DAY;
        out.push(Op { name: s.into(), real: c.clone(), mark: Some(c), end });
    }
    Ok(out)
}

/// 후보 한 벌을 판정해 out 에 적고 다시 읽는다 → (판정, 마지막 줄). a.venues 의 첫째 = 운영할 거래소.
pub fn run(a: &Ask, settle: &Path, out: &Path) -> Res<(&'static str, String)> {
    let c = find(&a.name).ok_or_else(|| format!("{}: 후보가 아님(at-lab list) — 운영 전략의 재생은 결산이 본다{}", a.name, crate::plugins::refused(&a.name)))?;
    let ([market], [target], [tf]) = (&a.markets[..], &a.targets[..], &a.tfs[..]) else { return Err("판정은 한 칸씩 — --markets·--targets·--tfs 는 하나만(--targets 안의 + 는 됨)".into()) };
    if let Some(w) = c.not_for(market, tf) { return Err(format!("{}: {w}", a.name)) }
    let fit: Vec<&Set> = c.sets.iter().filter(|s| (s.tf.is_empty() || s.tf == tf) && (a.sets.is_empty() || a.sets.iter().any(|x| x == s.name))).collect();
    let [set] = fit[..] else { return Err(format!("매개변수 벌을 하나만 고른다(--sets) — 맞는 것 {}개: {}", fit.len(), fit.iter().map(|s| s.name).collect::<Vec<_>>().join(" "))) };
    let ask = Ask { name: a.name.clone(), root: a.root.clone(), data: a.data.clone(), venues: a.venues.clone(), markets: a.markets.clone(), targets: a.targets.clone(), tfs: a.tfs.clone(), sets: vec![set.name.into()], start: None, end: None, common: true, min_trades: MIN_TRADES, workers: a.workers, now: a.now };
    let rows = matrix::run(&ask)?;
    if rows.len() != a.venues.len() { return Err(format!("거래소 {} 곳인데 칸이 {}개", a.venues.len(), rows.len())) }
    // 거래가 모자란 거래소는 센 것으로 치지 않는다
    let venues: Vec<(String, Option<f64>)> = rows.iter().map(|r| (r.at[0].clone(), r.scores.last().filter(|s| r.state == State::Ran && s.trades.len() >= MIN_TRADES).map(|s| s.calmar))).collect();
    let syms = target.split('+').map(|b| load(&a.data, (&a.venues[0], market, b), tf, set.rules.path, a.now).map(|s| (b.to_string(), s)).map_err(|e| format!("{b}: {e:?}"))).collect::<Res<Vec<_>>>()?;
    let cfg = at_runtime::yaml::config(&a.root.join("config.yaml"))?;
    let ops = settled(&cfg, &a.data, settle, a.now, &a.name)?;
    let limit = cfg["auto_promote"]["corr_threshold"].as_f64().filter(|x| *x > 0.0 && *x <= 1.0).ok_or("설정 auto_promote.corr_threshold 가 없거나 0~1 이 아님")?;
    let mut l = axes(c, set, &syms, fee(&a.venues[0], market), &venues, &ops, limit, a.workers)?;
    l.extend(crate::plugins::axis(&a.name, &cfg[&a.name], &syms));
    let v = verdict(&l);
    let list = |w: &str| l.iter().filter(|a| word(a) == w).map(|a| a.name).collect::<Vec<_>>().join(", ");
    let end = format!("verdict: {v} · fail [{}] · 모름 [{}] · caution [{}]", list("fail"), list("모름"), list("caution"));
    let mut md = vec![format!("# 승격 판정 {} {} — {} {}/{}/{}", a.name, set.name, target, a.venues[0], market, tf), String::new(), "| 축 | 값 | 합격 조건 | 적힌 곳 | 결과 |".into(), "|---|---|---|---|---|".into()];
    md.extend(l.iter().map(|a| format!("| {} | {} | {} | {} | {} |", a.name, a.value, a.rule, a.from, word(a))));
    md.extend([String::new(), end.clone(), String::new(), "- 모든 축이 합격이어야 합격이다. 모름은 합격이 아니다. 주의 = 20건 집중도만 못 넘음 — 사람이 보고 정한다.".into(),
        "- 여기서 재지 않는 것: 라이브 입력 일치(스킬 ⑦ — 운영 엔진으로 옮긴 뒤), 익절이 닿기만 하면 체결된다는 가정. 등록·사이징은 사람이 정한다.".into(), String::new(), "## 자료".into(), String::new()]);
    md.extend(syms.iter().map(|(_, s)| format!("- {}", s.print)));
    md.push(format!("- 결산 {} ({}까지)", settle.display(), ops.iter().map(|o| o.end).min_by(f64::total_cmp).map_or("없음 — ".into(), |t| date(t - 1.0))));
    let text = md.join("\n") + "\n" + &crate::plugins::mark(&a.name, &at_ops::settle::today(a.now));
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let f = out.join(format!("judge_{}_{market}_{target}_{tf}_{}.md", a.venues[0], set.name));
    at_ops::replace(&f, &text)?;
    if std::fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))? != text { return Err(format!("{}: 쓴 것과 읽은 것이 다름", f.display())) }
    print!("{text}");
    Ok((v, format!("{end} → {}", f.display())))
}
