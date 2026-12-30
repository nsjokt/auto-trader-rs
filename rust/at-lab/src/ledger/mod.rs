//! LLM 판단 장부 넷의 판정(M104.5) — 등록 문서 그대로: M61 코인·M62 미국·M65 보유·M66 SNS(docs/2026-12-09-m61…·12-10-m62…·12-11-m65…·12-11-m66…), 안건 A(docs/2026-12-27-m98-rule-a-prereg.md).
//! 판정 때가 안 됐으면 며칠·몇 건이 찼는지만 말한다 — 중간 성과를 보면 규칙을 고르게 된다. 장부는 읽기만 하고, 시세는 때가 됐을 때만 받는다.
pub mod np;
pub mod pair;
pub mod replay;

use crate::Res;
use at_data::venue::us as cal;
use at_jobs::ledger::book::{self, NOTIONAL};
use at_jobs::ledger::collect::{Fetch, COINS};
use at_jobs::ledger::js::{round, J};
use at_jobs::ledger::{judge::MODEL, us::SYMBOLS};
use at_jobs::obj;
use at_runtime::replay::{iso_utc, parse_iso};
use replay::{Blocked, Market};
use std::path::PathBuf;

pub const DAY: i64 = 86_400_000;
const STEP: i64 = 4 * 3_600_000;
const MIN_DAYS: i64 = 90;
const MIN_TRADES: usize = 150;
const MAX_DAYS_US: i64 = 180;      // 미국은 150건이 안 차도 여기서 자른다(M62 §4) — 거래 수 미달 = 불통과
const N_NULL: usize = 10_000;
/// 새 시계(12-26 모델 교체): 등록 문서에 적힌 첫 Opus 회차. 미국 장부의 첫 회차는 문서에 아직 없어 이 시각 뒤 모델을 부른 첫 줄로 찾는다.
const SWITCH: &str = "2026-12-26T16:02:00+00:00";
/// 안건 A 를 등록한 커밋 87256f45 의 시각(§3.1 의 5).
const RULE_A_AT: &str = "2026-12-27T07:53:54+00:00";

/// 회차 이름(코인 = 시각, 미국 = 날짜) → ms.
pub fn cycle_ms(c: &str) -> Res<i64> { Ok(if c.len() == 10 { parse_iso(&format!("{c}T00:00:00"))? } else { parse_iso(c)? }.div_euclid(1000)) }
pub fn iso_ms(t: i64) -> String { iso_utc(t * 1000) }
fn at(j: &J) -> Res<i64> { cycle_ms(j.str("cycle")?) }
pub fn judged(j: &J) -> bool { matches!(j.get("status").and_then(J::s), Some("ok" | "partial")) }
fn kind(e: &J) -> &str { e.get("type").and_then(J::s).unwrap_or("") }

/// 새 시계의 첫 회차(ms). None = 아직 없음.
pub fn start(js: &[J], us: bool) -> Res<Option<i64>> {
    let switch = parse_iso(SWITCH)?;
    for j in js {
        if j.some("prompt_sha256").is_none() || parse_iso(j.str("at")?)? < switch { continue }
        let raw = j.some("raw");
        let asked = raw.and_then(|r| r.get("fallback_from")).or(raw.and_then(|r| r.get("llm"))).and_then(J::s);
        if raw.is_some() && !asked.is_some_and(|m| m.starts_with(MODEL)) { return Err(format!("{}: the first cycle of the new clock did not ask {MODEL} — this differs from the registration", j.str("cycle")?)) }
        let t = at(j)?;
        if !us && t != switch.div_euclid(1000) { return Err(format!("the ledger's first Opus cycle {} differs from {SWITCH} of the registration", iso_ms(t))) }
        return Ok(Some(t));
    }
    Ok(None)
}
/// The time of a line: exit = time closed, entry = time entered, the rest = the cycle. opened = the time entered for exits too.
fn when(e: &J, opened: bool) -> Res<i64> { match kind(e) { "exit" => e.int(if opened { "entry_ms" } else { "exit_ms" }), "entry" => e.get("position").ok_or("an entry line has no position")?.int("entry_ms"), _ => at(e) } }
/// 새 시계의 기록: 첫 회차부터의 판단, 그 뒤에 들어간 거래(그 전에 연 보유는 청산도 뺀다).
pub fn since(js: &[J], ev: &[J], t0: i64) -> Res<(Vec<J>, Vec<J>)> {
    let (mut a, mut b) = (vec![], vec![]);
    for j in js { if at(j)? >= t0 { a.push(j.clone()) } }
    for e in ev { if when(e, true)? > t0 { b.push(e.clone()) } }
    Ok((a, b))
}
/// 절단까지의 기록. 절단 뒤에 닫힌 거래는 절단 때 열려 있던 보유다.
fn until(ev: Vec<J>, cut: i64) -> Res<Vec<J>> { let mut v = vec![]; for e in ev { if when(&e, false)? <= cut { v.push(e) } } Ok(v) }

/// 청산 하나. 이상한 값은 읽을 때 막는다.
#[derive(Clone, Debug)]
pub struct Trade { pub id: String, pub coin: String, pub dir: f64, pub sure: i64, pub entry: i64, pub exit: i64, pub gross: f64, pub cost: f64, pub funding: f64, pub pnl: f64, pub flip: f64 }
/// 청산 줄을 청산 시각순으로(같은 시각은 적힌 순서).
pub fn trades(ev: &[J]) -> Res<Vec<Trade>> {
    let mut v = ev.iter().filter(|e| kind(e) == "exit").map(|e| {
        let n = |k: &str| e.num(k).and_then(|x| if x.is_finite() { Ok(x) } else { Err(format!("{k} odd value")) });
        Ok(Trade { id: e.str("trade_id")?.into(), coin: e.str("coin")?.into(), dir: e.int("direction")? as f64, sure: e.int("confidence")?, entry: e.int("entry_ms")?, exit: e.int("exit_ms")?,
            gross: n("ret_gross")? * NOTIONAL, cost: n("cost_usd")?, funding: n("funding_usd")?, pnl: n("pnl_usd")?, flip: n("flip_pnl_usd")? })
    }).collect::<Res<Vec<_>>>()?;
    v.sort_by_key(|t| t.exit);
    Ok(v)
}
fn pnl(t: &[Trade]) -> Vec<f64> { t.iter().map(|x| x.pnl).collect() }

/// 절단 회차(M61·M62 §4): 첫 쓸 수 있는 판단부터 90일 이상 그리고 청산 150건 이상이 처음 함께 찬 회차. → (첫 회차, 절단)
pub fn cutoff(js: &[J], tr: &[Trade], us: bool) -> Res<Option<(i64, i64)>> {
    let Some(first) = js.iter().find(|j| judged(j)).map(at).transpose()? else { return Ok(None) };
    for j in js {
        let t = at(j)?;
        if t - first >= MIN_DAYS * DAY && (us && t - first >= MAX_DAYS_US * DAY || tr.iter().filter(|x| x.exit <= t).count() >= MIN_TRADES) { return Ok(Some((first, t))) }
    }
    Ok(None)
}

/// 운영 점검의 창 = 첫 기록부터 30일(M61·M62 §4). 성과가 아니라 한쪽 쏠림·쉬기만 함·실패를 본다.
const CHECK_DAYS: i64 = 30;
pub fn stop_check(js: &[J], ev: &[J], now: i64, us: bool) -> Res<J> {
    let Some(first) = js.first() else { return Err("not one record".into()) };
    let t0 = at(first)?;
    let mut win = vec![];
    for j in js { if at(j)? - t0 < CHECK_DAYS * DAY { win.push(j) } }
    // 분모 = 창 끝(또는 지금)까지의 예정 회차 — 조용히 멈춘 뒤도, 줄이 없는 회차도 누락이다
    let planned = if us { let d = |t: i64| t.div_euclid(DAY); (d(t0)..=(d(t0) + CHECK_DAYS - 1).min(d(now))).filter(|d| cal::is_trading_day(*d)).count() } else { ((CHECK_DAYS * DAY).min(now - t0).max(0) as u64).div_ceil(STEP as u64) as usize };
    let (n, planned) = (if us { SYMBOLS.len() } else { COINS.len() }, planned.max(win.len()));
    let (mut fails, mut dirs) = ((planned - win.len()) * n, vec![]);
    for j in &win {
        if j.str("status")? == "missed" { fails += n; continue }
        let bad = |c: &str| ["entry_failed", "settle_failed"].iter().any(|k| j.get(k).is_some_and(|v| v.arr().contains(&J::from(c))));
        for (c, d) in j.get("decisions").ok_or("a decision line has no decisions")?.obj() { if *d == J::Null || bad(c) { fails += 1 } else { dirs.push(d.str("direction")?) } }
    }
    let names: Vec<&J> = win.iter().filter_map(|j| j.get("cycle")).collect();
    fails += ev.iter().filter(|e| kind(e) == "entry_failed" && e.get("cycle").is_some_and(|c| names.contains(&c))).count();      // 미국은 다음 날 시가가 없던 것을 사건으로 적는다
    let count = |d: &str| dirs.iter().filter(|x| **x == d).count() as f64;
    let (long, short, flat, all) = (count("long"), count("short"), count("flat"), dirs.len() as f64);
    let top = if long + short > 0.0 { long.max(short) / (long + short) } else { 1.0 };
    let flat = if all > 0.0 { flat / all } else { 1.0 };
    let rate = fails as f64 / (planned * n) as f64;
    Ok(obj! {"fail_rate" => rate, "top_direction_share" => top, "flat_share" => flat, "expected_cycles" => planned as i64, "stop" => top >= 0.85 || flat >= 0.95 || rate > 0.20})
}
/// 30일이 찬 장부가 운영 규칙에 걸렸나(걸리면 그 장부는 판정 없음).
fn stopped(js: &[J], ev: &[J], now: i64, us: bool) -> Res<bool> { Ok(stop_check(js, ev, now, us)?.get("stop") == Some(&true.into())) }

/// 주 영분포: 판단 순서를 시간축으로 k 회차 원형 이동해 같은 시세에서 다시 돌린다. 실제 값도 같은 재생(k = 0).
pub struct Shift { pub pnl: f64, pub mdd: f64, pub n: usize, pub shifts: usize, pub p: f64, pub null_median: f64, pub null_mdd: f64 }
pub fn shift(n: usize, min_off: usize, sim: &dyn Fn(usize) -> Res<Vec<J>>) -> Res<Shift> {
    let one = |k| -> Res<(f64, f64, usize)> { let v = pnl(&trades(&sim(k)?)?); Ok((np::sum(&v), np::mdd(&v), v.len())) };
    let real = one(0)?;
    let null = (min_off..(n + 1).saturating_sub(min_off)).map(one).collect::<Res<Vec<_>>>()?;
    let (a, b): (Vec<f64>, Vec<f64>) = null.iter().map(|x| (x.0, x.1)).unzip();
    let (Some(med), Some(med_mdd)) = (np::median(&a), np::median(&b)) else { return Err(format!("{n} cycles are too few for the shifted replays")) };
    Ok(Shift { pnl: real.0, mdd: real.1, n: real.2, shifts: a.len(), p: (a.iter().filter(|x| **x >= real.0).count() + 1) as f64 / (a.len() + 1) as f64, null_median: med, null_mdd: med_mdd })
}

/// 보고만 하는 두 무작위 검정: 방향 부호 · 방향 이름표 순열. 지속·쏠림에 약해 판정에서 뺐다(M61 §4).
fn chance(tr: &[Trade], actual: f64) -> (f64, f64) {
    let core: Vec<f64> = tr.iter().map(|t| t.gross - t.funding).collect();
    let mut at: Vec<i64> = vec![];
    let group: Vec<usize> = tr.iter().map(|t| at.iter().position(|x| *x == t.entry).unwrap_or_else(|| { at.push(t.entry); at.len() - 1 })).collect();      // 같은 때 들어간 거래는 같은 부호
    let mut r = np::Rng::new(61);
    let share = |n: usize| n as f64 / N_NULL as f64;
    let sign = (0..N_NULL).filter(|_| { let s: Vec<f64> = at.iter().map(|_| [-1.0, 1.0][r.below(2)]).collect(); tr.iter().zip(&core).zip(&group).fold(0.0, |a, ((t, c), g)| a + (s[*g] * c - t.cost)) >= actual }).count();
    let (dir, mut r) = (tr.iter().map(|t| t.dir).collect::<Vec<_>>(), np::Rng::new(62));
    let label = (0..N_NULL).filter(|_| np::sum(&r.shuffled(&dir).iter().zip(tr.iter().zip(&core)).map(|(d, (t, c))| d * (c / t.dir) - t.cost).collect::<Vec<_>>()) >= actual).count();
    (share(sign), share(label))
}

/// M61·M62 §4 의 판정 네 줄과 보고. ev = 절단까지의 기록.
pub fn verdict(ev: &[J], js: &[J], days: f64, s: &Shift, us: bool) -> Res<J> {
    let tr = trades(ev)?;
    let v = pnl(&tr);
    let (total, h) = (np::sum(&v), v.len() / 2);
    let (h1, h2, mdd) = (np::sum(&v[..h]), np::sum(&v[h..]), np::mdd(&v));
    let timing = days >= MIN_DAYS as f64 && v.len() >= MIN_TRADES;
    let rules = [("1_pnl_pos", total > 0.0), ("2_shift_p<=0.05", s.p <= 0.05), ("3_halves_pos", h1 > 0.0 && h2 > 0.0), ("4_mdd_shallower_than_shift_median", mdd > s.null_mdd)];
    let (sign, label) = chance(&tr, total);
    let of = |f: &dyn Fn(&Trade) -> bool| np::mean(&tr.iter().filter(|t| f(t)).map(|t| t.pnl).collect::<Vec<_>>());
    // 모델별: 그 거래를 연 회차의 판단(미국은 하루 앞 판단의 for)을 낸 모델
    let mut llm: Vec<(&str, &str)> = vec![];
    for j in js { if let (Some(c), Some(m)) = (j.get(if us { "for" } else { "cycle" }).and_then(J::s), j.some("llm").and_then(J::s)) { llm.push((c, m)) } }
    let opened = |t: &Trade| ev.iter().find(|e| kind(e) == "entry" && e.get("position").and_then(|p| p.get("trade_id")).and_then(J::s) == Some(&t.id)).and_then(|e| e.get("cycle")).and_then(J::s);
    let mut tab = [obj! {}, obj! {}];
    for t in &tr {
        let m = opened(t).and_then(|c| llm.iter().find(|x| x.0 == c)).map_or("unknown", |x| x.1);
        for (tab, k) in tab.iter_mut().zip([m, if ["SPY", "QQQ", "IWM", "TLT"].contains(&t.coin.as_str()) { "etf" } else { "stock" }]) {
            let (n, x) = match tab.get(k) { Some(r) => (r.int("n")?, r.num("pnl_usd")?), None => (0, 0.0) };
            tab.set(k, obj! {"n" => n + 1, "pnl_usd" => round(x + t.pnl, 4)});
        }
    }
    let [by_llm, by_group] = tab;
    let gap = total - s.pnl;
    let out = obj! {"timing_met" => timing, "days" => days, "n_trades" => v.len() as i64, "pnl_usd" => total,
        "shift" => obj! {"actual_pnl" => s.pnl, "actual_mdd" => s.mdd, "actual_n" => s.n as i64, "n_shifts" => s.shifts as i64, "p" => s.p, "null_median" => s.null_median, "null_mdd_median" => s.null_mdd},
        "family_p" => s.p,      // M69 장부(docs/m69_ledger.csv)에 넣는 p(M65·M66 §5 추가 4 ⑯)
        "half1" => h1, "half2" => h2, "mdd_usd" => mdd, "rules" => J::Obj(rules.iter().map(|(k, x)| (k.to_string(), J::from(*x))).collect()), "pass" => timing && rules.iter().all(|r| r.1),
        "report_signflip_p" => sign, "report_perm_p" => label, "report_conf_hi_mean" => of(&|t| t.sure >= 4), "report_conf_lo_mean" => of(&|t| t.sure <= 2), "report_flip_pnl_usd" => np::sum(&tr.iter().map(|t| t.flip).collect::<Vec<_>>()),
        "by_llm" => by_llm, "ledger_minus_replay_usd" => gap};
    Ok(if us { out.with("by_group", by_group).with("ledger_replay_gap_flag", gap.abs() > 50.0) } else { out })
}

/// 안건 A 의 비교(§3): UTC 날짜마다 (규칙 있음 − 없음)의 손익 합, 날짜를 되풀이 뽑은 하루 평균 차의 2.5~97.5% 구간. from·to = 날(1970-01-01 부터).
pub fn compare(with: &[Trade], without: &[Trade], from: i64, to: i64) -> Res<(f64, f64, f64)> {
    let mut d = vec![0.0; usize::try_from(to - from + 1).map_err(|_| "the span is the wrong way round")?];
    for (l, sign) in [(with, 1.0), (without, -1.0)] { for t in l { *d.get_mut((t.exit.div_euclid(DAY) - from) as usize).ok_or("an exit outside the sample span")? += sign * t.pnl } }
    let (n, mut r) = (d.len(), np::SplitMix64(20_261_227));
    if n == 0 { return Err("no days in the sample".into()) }
    let mut m: Vec<f64> = (0..10_000).map(|_| (0..n).map(|_| d[(r.next() % n as u64) as usize]).sum::<f64>() / n as f64).collect();
    m.sort_by(f64::total_cmp);
    Ok((d.iter().sum::<f64>() / n as f64, m[249], m[9_749]))
}
/// 안건 A: 같은 판단·같은 시세로 규칙 없이 한 번, 규칙을 씌워 한 번(둘 다 빈손에서). cut 뒤의 청산은 '절단 때 열려 있는 거래' 라 뺀다.
pub fn rule_a(js: &[J], m: &Market, cut: i64) -> Res<J> {
    let seq = replay::seq(js)?;
    let mut n = Blocked::default();
    let closed = |ev: Vec<J>| -> Res<Vec<Trade>> { Ok(trades(&ev)?.into_iter().filter(|t| t.exit <= cut).collect()) };
    let (without, with) = (closed(replay::coins(&seq, 0, m, None)?)?, closed(replay::coins(&seq, 0, m, Some(&mut n))?)?);
    let day = |t: i64| t.div_euclid(DAY);
    let (mean, lo, hi) = compare(&with, &without, day(seq.first().ok_or("no cycles")?.0), day(cut))?;
    let at = parse_iso(RULE_A_AT)?.div_euclid(1000);
    let late = seq.iter().map(|x| x.0).find(|t| *t > at);
    let after = match late {      // 등록 뒤 회차에서 들어간 거래만(§3.1 의 5)
        Some(t) => { let f = |l: &[Trade]| l.iter().filter(|x| x.entry > t).cloned().collect::<Vec<_>>(); let (a, b) = (f(&with), f(&without)); let (mean, lo, hi) = compare(&a, &b, day(t), day(cut))?;
            obj! {"from" => iso_ms(t), "mean_daily_diff_usd" => mean, "lo_2.5" => lo, "hi_97.5" => hi, "with" => side(&a), "without" => side(&b)} }
        None => J::Null,
    };
    Ok(obj! {"verdict" => if lo > 0.0 { "better" } else if hi < 0.0 { "worse" } else { "no difference seen" }, "cutoff" => iso_ms(cut), "mean_daily_diff_usd" => mean, "lo_2.5" => lo, "hi_97.5" => hi,
        "report" => obj! {"with" => side(&with), "without" => side(&without), "blocked_entries" => n.entries, "close_only_flips" => n.close_only, "cost_saved_usd" => cost(&without) - cost(&with), "after_registration" => after}})
}
fn cost(t: &[Trade]) -> f64 { np::sum(&t.iter().map(|x| x.cost).collect::<Vec<_>>()) }
fn side(t: &[Trade]) -> J { let v = pnl(t); obj! {"n_trades" => v.len() as i64, "pnl_usd" => np::sum(&v), "mdd_usd" => np::mdd(&v), "cost_usd" => cost(t)} }

/// 장부 폴더 하나. 끊긴 사슬·깨진 줄은 읽을 때 오류.
pub struct Ledger { pub dir: PathBuf, pub js: Vec<J>, pub ev: Vec<J> }
impl Ledger {
    pub fn read(dir: PathBuf) -> Res<Ledger> {
        let bad = pair::integrity(&dir)?;
        if !bad.is_empty() { return Err(format!("integrity of the ledger failed — verdict withheld: {}", bad.join(" · "))) }
        let l = |n: &str| book::lines(&dir.join(n));
        Ok(Ledger { js: l("judgments.jsonl")?, ev: l("events.jsonl")?, dir })
    }
}

pub struct Ask<'a> { pub which: String, pub stop: bool, pub rule_a: bool, pub data: PathBuf, pub root: PathBuf, pub now: i64, pub get: Fetch<'a> }
/// → (마지막 줄, 종료 코드): 0 = 통과·계속 · 2 = 불통과·중단·아직 때가 아님.
pub fn run(a: &Ask) -> Res<(String, i32)> {
    let (name, task) = match a.which.as_str() { "coin" => ("live_judge", "m61"), "us" => ("live_judge_us", "m62"), "pos" => ("live_judge_pos", "m65"), "sns" => ("live_judge_sns", "m66"), x => return Err(format!("unknown ledger {x} — coin|us|pos|sns")) };
    if a.rule_a && (a.which != "coin" || a.stop) { return Err("--rule-a goes only with the verdict of coin".into()) }
    let us = a.which == "us";
    let l = Ledger::read(a.data.join(name))?;
    if l.js.is_empty() { return Err(format!("{}: not one record", l.dir.display())) }
    let Some(t0) = start(&l.js, us)? else { return Ok(("nothing yet: the first cycle of the new clock (Opus) is not in the ledger — no verdict, no check".into(), 2)) };
    let (js, ev) = since(&l.js, &l.ev, t0)?;
    let (from, days) = (if us { cal::iso(t0 / DAY) } else { iso_ms(t0) }, (a.now - t0) as f64 / DAY as f64);
    if days < CHECK_DAYS as f64 { if a.stop { return Ok((format!("not yet: day {days:.1} of the new clock (from {from}) — the operation check comes once, after {CHECK_DAYS} days"), 2)) } }
    else {
        let s = stop_check(&js, &ev, a.now, us)?;
        let hit = s.get("stop") == Some(&true.into());
        if a.stop { println!("{}", s.indented()) }
        if a.stop || hit { return Ok((format!("operation check ({CHECK_DAYS} days from {from}): {}", if hit { "stop — no verdict for this ledger" } else { "go on" }), if hit { 2 } else { 0 })) }
    }
    let out = a.root.join("results").join(task);
    let file = out.join(if a.rule_a { "rule_a.json" } else { "verdict.json" });
    if file.exists() { return Err(format!("already judged → {} (a verdict is given only once — no running again to pick)", file.display())) }
    let r = if ["pos", "sns"].contains(&a.which.as_str()) { match pair::judge(a, &l, (js, ev), t0, &out)? { Ok(r) => r, Err(wait) => return Ok((wait, 2)) } } else {
        let tr = trades(&ev)?;
        let Some((first, cut)) = cutoff(&js, &tr, us)? else {
            let last = at(js.last().ok_or("the new clock has no record")?)?;
            let done = js.iter().find(|j| judged(j)).map(at).transpose()?.map_or(0, |f| (last - f).div_euclid(DAY));
            return Ok((format!("not yet: new clock (from {from}) {done}/{MIN_DAYS} days · closed {}/{MIN_TRADES} — no verdict{}", tr.len(), if a.rule_a { " (proposal A only after M61 has reached its verdict)" } else { "" }), 2));
        };
        let js: Vec<J> = js.into_iter().filter(|j| at(j).is_ok_and(|t| t <= cut)).collect();
        let kept = until(ev, cut)?;
        let cache = out.join("eval_cache");
        let m = if us { replay::load_us(a.get, &cache, t0, cut)? } else { replay::load_coins(a.get, &cache, t0, cut + 5 * book::M)? };
        if a.rule_a { rule_a(&js, &m, cut)? } else {
            let seq = replay::seq(&js)?;
            let s = shift(seq.len(), if us { 5 } else { 6 }, &|k| if us { replay::us(&seq, k, &m) } else { replay::coins(&seq, k, &m, None) })?;
            let v = verdict(&kept, &js, (cut - first) as f64 / DAY as f64, &s, us)?;
            let v = if us { v } else { v.with("recheck", obj! {"replay" => pair::replay_check(&kept, &m)?, "funding" => pair::funding_check(&kept, &m)?}) };      // 12-27 전 기록기의 두 결함이 실제로 있었는지 센다(M61 §7)
            let word = if v.get("pass") == Some(&true.into()) { "pass" } else { "fail" };
            obj! {"verdict" => word, "clock_from" => from.as_str(), "cutoff" => if us { cal::iso(cut / DAY) } else { iso_ms(cut) }}.merge(v).with("stop_check", stop_check(&js, &kept, a.now, us)?).with("inputs", pair::fingerprint(&[&l], &cache)?)
        }
    };
    let word = r.str("verdict")?.to_string();
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    at_ops::replace(&file, &r.indented())?;
    println!("{}", r.indented());
    Ok((format!("verdict: {word} → {}", file.display()), if ["pass", "better"].contains(&word.as_str()) { 0 } else { 2 }))
}
