//! 결산의 계산 — 거래와 일별 자본에서 요약 숫자. 파일도 프로그램도 부르지 않는다.
//! 날 = 1970-01-01 부터의 날 수(UTC), 시각 = 마이크로초.
use super::{Trade, DAY_US};
use crate::text::round;
use crate::Res;
use at_engines::spec::{days, iso_day};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const WALLET: f64 = 5000.0;      // 코인 계좌. 주식 지갑은 저마다 설정의 크기(wallet_usd)로
pub type Curve = Vec<(i64, f64)>;

/// (가장 깊은 낙폭, 그 자리).
fn drawdown(v: &[f64]) -> (f64, usize) {
    let (mut top, mut low) = (f64::MIN, (0.0, 0));
    for (i, x) in v.iter().enumerate() { top = top.max(*x); if x / top - 1.0 < low.0 { low = (x / top - 1.0, i) } }
    low
}
fn mean(v: &[f64]) -> f64 { v.iter().sum::<f64>() / v.len() as f64 }
fn median(v: &[f64]) -> f64 { let mut v = v.to_vec(); v.sort_by(f64::total_cmp); let n = v.len(); (v[(n - 1) / 2] + v[n / 2]) / 2.0 }
fn values(c: &[(i64, f64)]) -> Vec<f64> { c.iter().map(|x| x.1).collect() }

/// 일별 자본 곡선 → 요약. 최대 낙폭(12-21 사용자 결정) = 일 마감 곡선과 거래마다 실현 곡선(realized, 시각은 마이크로초) 중 깊은 쪽 —
/// 같은 날 안에 손실이 났다 회복하면 일 마감만으로는 안 보인다. year = 한 해의 점 수(코인 365 · 주식 252).
pub fn curve_stats(eq: &[(i64, f64)], year: f64, realized: &[(i64, f64)]) -> Value {
    let (a, z, v) = (eq[0], eq[eq.len() - 1], values(eq));
    let years = (z.0 - a.0).max(1) as f64 / 365.25;
    let r: Vec<f64> = v.windows(2).map(|w| w[1] / w[0] - 1.0).collect();
    let (mut m, i) = drawdown(&v);
    let mut bottom = eq[i].0;
    let (m2, i2) = drawdown(&values(realized));
    if m2 < m { (m, bottom) = (m2, realized[i2].0.div_euclid(DAY_US)) }
    let cagr = (z.1 / a.1).powf(1.0 / years) - 1.0;
    let sd = (r.iter().map(|x| (x - mean(&r)).powi(2)).sum::<f64>() / (r.len().max(2) - 1) as f64).sqrt();
    let ends: Vec<(String, f64)> = eq[1..].iter().map(|x| (iso_day(x.0)[..7].to_string(), x.1)).collect::<BTreeMap<_, _>>().into_iter().collect();
    let mon: Vec<(&str, f64)> = ends.iter().enumerate().map(|(i, e)| (e.0.as_str(), e.1 - if i == 0 { a.1 } else { ends[i - 1].1 })).collect();      // 첫 달 = 시작 자본에서부터
    let worst = mon.iter().fold(None, |w: Option<&(&str, f64)>, x| if w.is_none_or(|w| x.1 < w.1) { Some(x) } else { w });
    let (mut top, mut run, mut longest) = (f64::MIN, 0, 0);
    for x in &v { top = top.max(*x); run = if *x < top { run + 1 } else { 0 }; longest = longest.max(run) }
    json!({"start": iso_day(a.0), "end": iso_day(z.0), "years": round(years, 1), "begin_usd": round(a.1, 2), "final_usd": round(z.1, 2), "pnl_usd": round(z.1 - a.1, 2), "total_pct": round((z.1 / a.1 - 1.0) * 100.0, 1),
           "cagr_pct": round(cagr * 100.0, 1), "mdd_pct": round(m * 100.0, 1), "mdd_bottom": iso_day(bottom), "calmar": (m != 0.0).then(|| round(cagr / m.abs(), 2)), "sharpe": (sd > 0.0).then(|| round(mean(&r) / sd * year.sqrt(), 2)),
           "worst_month_usd": worst.map_or(0.0, |x| round(x.1, 0)), "worst_month": worst.map_or("", |x| x.0), "pos_months": mon.iter().filter(|x| x.1 > 0.0).count(), "months": mon.len(), "longest_underwater_days": longest})
}

/// 거래마다 실현 곡선: 시작 자본 한 점 + 청산 순서대로(같은 시각은 손실 먼저).
fn realized(t: &[Trade]) -> Curve {
    let mut c: Vec<(i64, f64)> = t.iter().map(|x| (x.closed, x.pnl)).collect();
    c.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut cap = WALLET;
    std::iter::once((c[0].0 - 1, cap)).chain(c.iter().map(|x| { cap += x.1; (x.0, cap) })).collect()
}

/// 코인 엔진마다 한 줄, 많이 번 순.
pub fn engine_rows(t: &[Trade]) -> Vec<Value> {
    let mut by: BTreeMap<&str, Vec<&Trade>> = BTreeMap::new();
    for x in t { by.entry(&x.engine).or_default().push(x) }
    let mut rows: Vec<(f64, Value)> = by.into_iter().map(|(e, mut g)| {
        g.sort_by_key(|x| x.closed);
        let (mut sum, mut top, mut low, mut run, mut most, mut year) = (0.0, 0.0f64, 0.0f64, 0, 0, BTreeMap::<String, f64>::new());
        for x in &g {
            sum += x.pnl;
            top = top.max(sum);
            low = low.min(sum - top);
            run = if x.pnl < 0.0 { run + 1 } else { 0 };
            most = most.max(run);
            *year.entry(iso_day(x.closed.div_euclid(DAY_US))[..4].into()).or_default() += x.pnl;
        }
        let pct: Vec<f64> = g.iter().map(|x| x.pnl / x.size).collect();
        let part = |up: bool| -> Vec<f64> { g.iter().filter(|x| if up { x.pnl > 0.0 } else { x.pnl < 0.0 }).map(|x| x.pnl / x.size).collect() };
        let (win, lose) = (part(true), part(false));
        let (won, lost) = (g.iter().map(|x| x.pnl.max(0.0)).sum::<f64>(), -g.iter().map(|x| x.pnl.min(0.0)).sum::<f64>());
        let hold: Vec<f64> = g.iter().map(|x| (x.closed - x.opened) as f64 / DAY_US as f64).collect();
        let first = g.iter().map(|x| x.opened).min().unwrap_or(0).div_euclid(DAY_US);
        let p = |v: f64, n: usize| round(v * 100.0, n);
        (round(sum, 2), json!({"engine": e, "first": iso_day(first)[..7], "trades": g.len(), "win_pct": p(win.len() as f64 / g.len() as f64, 0) as i64, "pnl_usd": round(sum, 2), "pf": (lost != 0.0).then(|| round(won / lost, 2)),
            "avg_pct": p(mean(&pct), 2), "median_pct": p(median(&pct), 2), "best_pct": p(pct.iter().copied().fold(f64::MIN, f64::max), 1), "worst_pct": p(pct.iter().copied().fold(f64::MAX, f64::min), 1),
            "avg_win_pct": (!win.is_empty()).then(|| p(mean(&win), 2)), "avg_loss_pct": (!lose.is_empty()).then(|| p(mean(&lose), 2)), "payoff": (!win.is_empty() && !lose.is_empty()).then(|| round(mean(&win) / -mean(&lose), 2)),
            "max_dd_usd": round(low, 2), "max_consec_loss": most, "avg_hold_days": round(mean(&hold), 1), "yearly": year.into_iter().map(|(y, v)| (y, json!(round(v, 2)))).collect::<Map<_, _>>()}))
    }).collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    rows.into_iter().map(|x| x.1).collect()
}

/// 빈 날은 앞 값으로(맨 앞은 뒤 값) 채운 [a, z] 의 하루 한 점.
fn daily(c: &[(i64, f64)], a: i64, z: i64) -> Vec<f64> {
    let (mut i, mut last) = (0, c.iter().find(|x| x.0 >= a).or(c.last()).map_or(0.0, |x| x.1));
    (a..=z).map(|d| { while i < c.len() && c[i].0 <= d { if c[i].0 >= a { last = c[i].1 } i += 1 } last }).collect()
}

/// 거래와 주식 지갑들(이름 · 일별 자본 · 덧붙일 칸) → 결산 요약.
pub fn build(t: &[Trade], eq: &[(String, Curve, Value)]) -> Res<Value> {
    let mut by: BTreeMap<i64, f64> = BTreeMap::new();
    for x in t { *by.entry(x.closed.div_euclid(DAY_US)).or_default() += x.pnl }
    let (a, z) = (*by.keys().next().ok_or("not one coin trade")? - 1, *by.keys().next_back().ok_or("")?);      // the day before the first close = starting capital
    let mut cap = WALLET;
    let coin: Curve = (a..=z).map(|d| { cap += by.get(&d).unwrap_or(&0.0); (d, cap) }).collect();
    let mut crypto = curve_stats(&coin, 365.0, &realized(t));
    crypto["trades"] = json!(t.len());
    let mut equity = Map::new();
    for (k, c, more) in eq {
        if c.is_empty() { return Err(format!("{k}: the equity curve is empty")) }
        let mut s = curve_stats(c, 252.0, &[]);
        for (n, v) in more.as_object().into_iter().flatten() { s[n] = v.clone() }
        equity.insert(k.clone(), s);
    }
    // 전체 합계: 코인 첫 거래일에 지갑마다 제 크기로 시작했다고 가정
    let end = eq.iter().filter_map(|x| x.1.last()).map(|x| x.0).chain([z]).max().unwrap_or(z);
    let mut parts: Vec<(&str, Vec<f64>)> = vec![];
    let mut all = vec![("crypto", &coin, WALLET)];
    for (k, c, more) in eq { all.push((k, c, more["wallet_usd"].as_f64().filter(|w| *w > 0.0).ok_or_else(|| format!("{k}: no wallet size"))?)) }
    for (k, c, size) in all {
        let c: Curve = c.iter().filter(|x| x.0 >= a).copied().collect();
        let first = c.first().ok_or_else(|| format!("{k}: no capital after {}", iso_day(a)))?.1;
        parts.push((k, daily(&c, a, end).into_iter().map(|v| v / first * size).collect()));
    }
    let n = (end - a + 1) as usize;
    let total: Vec<f64> = (0..n).map(|i| parts.iter().map(|p| p.1[i]).sum()).collect();
    parts.push(("total", total.clone()));
    let mut yearly = vec![];
    let mut prev = 0;
    for i in (0..n).filter(|i| i + 1 == n || iso_day(a + *i as i64)[..4] != iso_day(a + *i as i64 + 1)[..4]) {
        let mut y = json!({"year": iso_day(a + i as i64)[..4].parse::<i64>().unwrap_or(0), "total_pct": round((total[i] / total[prev] - 1.0) * 100.0, 1)});
        for (k, v) in &parts { y[*k] = json!(round(v[i] - v[prev], 0)) }
        yearly.push(y);
        prev = i;
    }
    // 주마다 일요일 값, 마지막 주 라벨 = 실제 마지막 날
    let week: Vec<Value> = (0..n).filter(|i| i + 1 == n || (a + *i as i64 + 3).rem_euclid(7) == 6).map(|i| json!([iso_day(a + i as i64), round(total[i], 0)])).collect();
    let whole: Curve = total.iter().enumerate().map(|(i, v)| (a + i as i64, *v)).collect();
    // shortcut: 합계는 주식 지갑이 하루 한 점뿐이라 일 마감 기준(코인 줄은 거래마다 포함)
    Ok(json!({"crypto": crypto, "engines": engine_rows(t), "equity": equity, "total": curve_stats(&whole, 365.0, &[]), "yearly": yearly, "curve": week}))
}

/// 전략 → 엔진 하나의 시작 자본. 엔진마다 비중이 다르면 뺀다.
pub fn seeds(cfg: &Value) -> Res<BTreeMap<&'static str, f64>> {
    let base = cfg["isolation"]["base_capital_usd"].as_f64().ok_or("config has no isolation.base_capital_usd")?;
    let mut w: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    for p in at_engines::spec::plans(cfg)?.iter().filter(|p| !p.decl.aux()) { w.entry(p.decl.id).or_default().push(p.weight) }
    Ok(w.into_iter().filter(|(_, v)| v[0] > 0.0 && v.iter().all(|x| *x == v[0])).map(|(k, v)| (k, base * v[0])).collect())
}

/// [a, z] 의 값. 양 끝에서 닷새 넘게 비면 None — 짧은 자료로 '같은 기간'이라 적지 않는다.
fn span(p: &[(i64, f64)], a: i64, z: i64) -> Option<Curve> {
    let v: Curve = p.iter().filter(|x| (a..=z).contains(&x.0)).copied().collect();
    (v.first()?.0 - a <= 5 && z - v.last()?.0 <= 5).then_some(v)
}

/// 비교 기준 둘(M100.1): 같은 기간 그냥 보유(name = "" 이면 뺀다) · 예금(연 apr, 복리).
fn bench(c: &[(i64, f64)], apr: f64, name: &str) -> Value {
    let (a, z) = (c[0], c[c.len() - 1]);
    let years = (z.0 - a.0) as f64 / 365.25;
    if z.0 - a.0 < 2 || a.1 == 0.0 { return Value::Null }
    let pct = |g: f64| json!({"total_pct": round((g - 1.0) * 100.0, 1), "cagr_pct": round((g.powf(1.0 / years) - 1.0) * 100.0, 1)});
    let (mut hold, mut cash) = (pct(z.1 / a.1), pct((1.0 + apr).powf(years)));
    hold["mdd_pct"] = json!(round(drawdown(&values(c)).0 * 100.0, 1));
    hold["name"] = json!(name);
    cash["apr_pct"] = json!(round(apr * 100.0, 2));
    json!({"years": round(years, 1), "hold": if name.is_empty() { Value::Null } else { hold }, "cash": cash})
}

/// 요약 줄마다 bench 를 붙인다. 두 거래소를 맞잡는 전략(김프)은 보유 비교가 뜻이 없어 예금만. price = 이름 → 일별 값(없으면 빈 것).
pub fn add_bench(snap: &mut Value, t: &[Trade], cfg: &Value, mut price: impl FnMut(&str) -> Res<Curve>) -> Res<()> {
    let apr = match &cfg["account"]["floor_apr_annual"] { Value::Null => 0.0, v => v.as_f64().ok_or_else(|| format!("config account.floor_apr_annual: not a number ({v})"))?.max(0.0) };
    let day = |v: &Value| days(v.as_str().unwrap_or(""));
    let mut cache: BTreeMap<String, Curve> = BTreeMap::new();
    let mut px = |n: &str| -> Res<Curve> { if !cache.contains_key(n) { cache.insert(n.into(), price(n)?); } Ok(cache[n].clone()) };
    let mut put = |row: &mut Value, name: &str, label: &str, a: i64, z: i64| -> Res<()> {
        let s = if name.is_empty() { Some(vec![(a, 1.0), (z, 1.0)]) } else { span(&px(name)?, a, z) };
        if let Some(b) = s.map(|s| bench(&s, apr, label)).filter(|b| !b.is_null()) { row["bench"] = b }
        Ok(())
    };
    let end = day(&snap["crypto"]["end"])?;
    let from = day(&snap["crypto"]["start"])?;
    put(&mut snap["crypto"], "BTC", "Bitcoin", from, end)?;
    for v in snap["equity"].as_object_mut().into_iter().flat_map(|m| m.values_mut()) { let (a, z) = (day(&v["start"])?, day(&v["end"])?); put(v, "SPY", "SPY (dividends reinvested)", a, z)? }
    let mut first: BTreeMap<&str, i64> = BTreeMap::new();
    let mut syms: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for x in t {
        let d = x.opened.div_euclid(DAY_US);
        first.entry(&x.engine).and_modify(|v| *v = d.min(*v)).or_insert(d);
        syms.entry(&x.engine).or_default().insert(&x.symbol);
    }
    let seed = seeds(cfg)?;
    let mut rows = snap["engines"].take();
    let moved: BTreeMap<String, f64> = rows.as_array().into_iter().flatten().filter_map(|r| Some((r["engine"].as_str()?.strip_suffix("_rebalance")?.to_string(), r["pnl_usd"].as_f64()?))).collect();
    for r in rows.as_array_mut().into_iter().flatten() {
        let e = r["engine"].as_str().unwrap_or("").to_string();
        let Some((st, cap)) = seed.iter().filter(|(k, _)| e.strip_prefix(**k).is_some_and(|x| x.starts_with('_'))).max_by_key(|(k, _)| k.len()) else { continue };
        if e.ends_with("_rebalance") { continue }
        let one = syms.get(e.as_str()).filter(|s| s.len() == 1).and_then(|s| s.first()).copied().unwrap_or("BTC");
        let (name, label) = if at_engines::registry::find(st).is_some_and(|x| x.decl.hedge()) { ("", "") } else { (one, if one == "BTC" { "Bitcoin" } else { one }) };      // hedge = two markets against each other — not compared with holding one coin
        put(r, name, label, first[e.as_str()], end)?;
        if r["bench"].is_object() {
            let g = 1.0 + (r["pnl_usd"].as_f64().unwrap_or(0.0) + moved.get(*st).unwrap_or(&0.0)) / cap;      // 김프 원화 재조정 손익은 따로 적힌 같은 지갑의 줄
            r["seed_usd"] = json!(round(*cap, 2));
            r["cagr_pct"] = json!((g > 0.0).then(|| round((g.powf(1.0 / ((end - first[e.as_str()]) as f64 / 365.25).max(1e-9)) - 1.0) * 100.0, 1)));
        }
    }
    snap["engines"] = rows;
    // 전체 = 비트코인(코인 계좌) 1 : SPY(주식 지갑 크기의 합 ÷ 코인 계좌)
    let (a, z) = (day(&snap["total"]["start"])?, day(&snap["total"]["end"])?);
    let (b, s, n) = (px("BTC")?, px("SPY")?, snap["equity"].as_object().into_iter().flat_map(|m| m.values()).filter_map(|v| v["wallet_usd"].as_f64()).sum::<f64>() / WALLET);
    if span(&b, a, z).is_some() && span(&s, a, z).is_some() {
        let (b, s) = (hold_through(&b, a, z), hold_through(&s, a, z));
        let mix: Curve = (a..=z).zip(b.iter().zip(&s)).map(|(d, (x, y))| (d, (x / b[0] + n * y / s[0]) / (1.0 + n))).collect();
        let m = bench(&mix, apr, &format!("Bitcoin 1 : SPY {}", round(n, 1)));
        if !m.is_null() { snap["total"]["bench"] = m }
    }
    Ok(())
}
/// 시장이 쉰 날은 그 앞 값(구간 앞의 자료까지 본다) — 장이 쉰 날에 시작하면 앞 종가로 산 것으로 본다.
fn hold_through(c: &[(i64, f64)], a: i64, z: i64) -> Vec<f64> {
    let from = c.iter().rev().find(|x| x.0 <= a).map_or(a, |x| x.0);
    daily(c, from, z)[(a - from) as usize..].to_vec()
}
