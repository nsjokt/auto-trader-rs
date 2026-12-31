//! Verdicts of the four LLM judgement ledgers (M104.5) — exactly as registered: M61 coins, M62 US, M65 holdings, M66 SNS (docs/2026-12-09-m61… · 12-10-m62… · 12-11-m65… · 12-11-m66…), proposal A (docs/2026-12-27-m98-rule-a-prereg.md).
//! Before its time it only says how many days and trades there are — whoever sees results on the way starts picking rules. Ledgers are only read, and quotes are fetched only when the time has come.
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
const MAX_DAYS_US: i64 = 180;      // the US one is cut off here even without 150 trades (M62 §4) — too few trades = fail
const N_NULL: usize = 10_000;
/// The new clock (change of model on 12-26): the first Opus cycle as written in the registered document. That of the US ledger is not in a document yet, so it is found as the first line after this time that called a model.
const SWITCH: &str = "2026-12-26T16:02:00+00:00";
/// Time of commit 87256f45, which registered proposal A (§3.1, 5).
const RULE_A_AT: &str = "2026-12-27T07:53:54+00:00";

/// Name of a cycle (coins = time, US = date) → ms.
pub fn cycle_ms(c: &str) -> Res<i64> { Ok(if c.len() == 10 { parse_iso(&format!("{c}T00:00:00"))? } else { parse_iso(c)? }.div_euclid(1000)) }
pub fn iso_ms(t: i64) -> String { iso_utc(t * 1000) }
fn at(j: &J) -> Res<i64> { cycle_ms(j.str("cycle")?) }
pub fn judged(j: &J) -> bool { matches!(j.get("status").and_then(J::s), Some("ok" | "partial")) }
fn kind(e: &J) -> &str { e.get("type").and_then(J::s).unwrap_or("") }

/// First cycle of the new clock (ms). None = not there yet.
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
/// Records of the new clock: decisions from the first cycle on, and trades entered after it (for holdings opened before, the exits are left out too).
pub fn since(js: &[J], ev: &[J], t0: i64) -> Res<(Vec<J>, Vec<J>)> {
    let (mut a, mut b) = (vec![], vec![]);
    for j in js { if at(j)? >= t0 { a.push(j.clone()) } }
    for e in ev { if when(e, true)? > t0 { b.push(e.clone()) } }
    Ok((a, b))
}
/// Records up to the cutoff. A trade closed after the cutoff was a holding still open at it.
fn until(ev: Vec<J>, cut: i64) -> Res<Vec<J>> { let mut v = vec![]; for e in ev { if when(&e, false)? <= cut { v.push(e) } } Ok(v) }

/// One exit. Odd values are stopped when reading.
#[derive(Clone, Debug)]
pub struct Trade { pub id: String, pub coin: String, pub dir: f64, pub sure: i64, pub entry: i64, pub exit: i64, pub gross: f64, pub cost: f64, pub funding: f64, pub pnl: f64, pub flip: f64 }
/// Exit rows in order of exit time (at the same time, as written).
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

/// Cutoff cycle (M61, M62 §4): the first cycle with both 90 days or more since the first usable decision and 150 exits or more. → (first cycle, cutoff)
pub fn cutoff(js: &[J], tr: &[Trade], us: bool) -> Res<Option<(i64, i64)>> {
    let Some(first) = js.iter().find(|j| judged(j)).map(at).transpose()? else { return Ok(None) };
    for j in js {
        let t = at(j)?;
        if t - first >= MIN_DAYS * DAY && (us && t - first >= MAX_DAYS_US * DAY || tr.iter().filter(|x| x.exit <= t).count() >= MIN_TRADES) { return Ok(Some((first, t))) }
    }
    Ok(None)
}

/// Window of the operation check = 30 days from the first record (M61, M62 §4). It looks at one-sidedness, only resting and failures, not at results.
const CHECK_DAYS: i64 = 30;
pub fn stop_check(js: &[J], ev: &[J], now: i64, us: bool) -> Res<J> {
    let Some(first) = js.first() else { return Err("not one record".into()) };
    let t0 = at(first)?;
    let mut win = vec![];
    for j in js { if at(j)? - t0 < CHECK_DAYS * DAY { win.push(j) } }
    // Denominator = planned cycles up to the end of the window (or now) — after a silent stop, or without a line, a cycle is missed too
    let planned = if us { let d = |t: i64| t.div_euclid(DAY); (d(t0)..=(d(t0) + CHECK_DAYS - 1).min(d(now))).filter(|d| cal::is_trading_day(*d)).count() } else { ((CHECK_DAYS * DAY).min(now - t0).max(0) as u64).div_ceil(STEP as u64) as usize };
    let (n, planned) = (if us { SYMBOLS.len() } else { COINS.len() }, planned.max(win.len()));
    let (mut fails, mut dirs) = ((planned - win.len()) * n, vec![]);
    for j in &win {
        if j.str("status")? == "missed" { fails += n; continue }
        let bad = |c: &str| ["entry_failed", "settle_failed"].iter().any(|k| j.get(k).is_some_and(|v| v.arr().contains(&J::from(c))));
        for (c, d) in j.get("decisions").ok_or("a decision line has no decisions")?.obj() { if *d == J::Null || bad(c) { fails += 1 } else { dirs.push(d.str("direction")?) } }
    }
    let names: Vec<&J> = win.iter().filter_map(|j| j.get("cycle")).collect();
    fails += ev.iter().filter(|e| kind(e) == "entry_failed" && e.get("cycle").is_some_and(|c| names.contains(&c))).count();      // the US ledger records it as an event when the next day's open was not there
    let count = |d: &str| dirs.iter().filter(|x| **x == d).count() as f64;
    let (long, short, flat, all) = (count("long"), count("short"), count("flat"), dirs.len() as f64);
    let top = if long + short > 0.0 { long.max(short) / (long + short) } else { 1.0 };
    let flat = if all > 0.0 { flat / all } else { 1.0 };
    let rate = fails as f64 / (planned * n) as f64;
    Ok(obj! {"fail_rate" => rate, "top_direction_share" => top, "flat_share" => flat, "expected_cycles" => planned as i64, "stop" => top >= 0.85 || flat >= 0.95 || rate > 0.20})
}
/// Did a ledger with its 30 days full break an operation rule (if so, it gets no verdict)?
fn stopped(js: &[J], ev: &[J], now: i64, us: bool) -> Res<bool> { Ok(stop_check(js, ev, now, us)?.get("stop") == Some(&true.into())) }

/// Main null distribution: shifts the order of decisions in a circle by k cycles along time and runs it again on the same quotes. The real value is the same replay (k = 0).
pub struct Shift { pub pnl: f64, pub mdd: f64, pub n: usize, pub shifts: usize, pub p: f64, pub null_median: f64, pub null_mdd: f64 }
pub fn shift(n: usize, min_off: usize, sim: &dyn Fn(usize) -> Res<Vec<J>>) -> Res<Shift> {
    let one = |k| -> Res<(f64, f64, usize)> { let v = pnl(&trades(&sim(k)?)?); Ok((np::sum(&v), np::mdd(&v), v.len())) };
    let real = one(0)?;
    let null = (min_off..(n + 1).saturating_sub(min_off)).map(one).collect::<Res<Vec<_>>>()?;
    let (a, b): (Vec<f64>, Vec<f64>) = null.iter().map(|x| (x.0, x.1)).unzip();
    let (Some(med), Some(med_mdd)) = (np::median(&a), np::median(&b)) else { return Err(format!("{n} cycles are too few for the shifted replays")) };
    Ok(Shift { pnl: real.0, mdd: real.1, n: real.2, shifts: a.len(), p: (a.iter().filter(|x| **x >= real.0).count() + 1) as f64 / (a.len() + 1) as f64, null_median: med, null_mdd: med_mdd })
}

/// Two random tests that are only reported: signs of the sides · permuting the labels of the sides. Weak against persistence and one-sidedness, so not part of the verdict (M61 §4).
fn chance(tr: &[Trade], actual: f64) -> (f64, f64) {
    let core: Vec<f64> = tr.iter().map(|t| t.gross - t.funding).collect();
    let mut at: Vec<i64> = vec![];
    let group: Vec<usize> = tr.iter().map(|t| at.iter().position(|x| *x == t.entry).unwrap_or_else(|| { at.push(t.entry); at.len() - 1 })).collect();      // trades entered at the same time share a sign
    let mut r = np::Rng::new(61);
    let share = |n: usize| n as f64 / N_NULL as f64;
    let sign = (0..N_NULL).filter(|_| { let s: Vec<f64> = at.iter().map(|_| [-1.0, 1.0][r.below(2)]).collect(); tr.iter().zip(&core).zip(&group).fold(0.0, |a, ((t, c), g)| a + (s[*g] * c - t.cost)) >= actual }).count();
    let (dir, mut r) = (tr.iter().map(|t| t.dir).collect::<Vec<_>>(), np::Rng::new(62));
    let label = (0..N_NULL).filter(|_| np::sum(&r.shuffled(&dir).iter().zip(tr.iter().zip(&core)).map(|(d, (t, c))| d * (c / t.dir) - t.cost).collect::<Vec<_>>()) >= actual).count();
    (share(sign), share(label))
}

/// The four verdict lines of M61, M62 §4 and the report. ev = records up to the cutoff.
pub fn verdict(ev: &[J], js: &[J], days: f64, s: &Shift, us: bool) -> Res<J> {
    let tr = trades(ev)?;
    let v = pnl(&tr);
    let (total, h) = (np::sum(&v), v.len() / 2);
    let (h1, h2, mdd) = (np::sum(&v[..h]), np::sum(&v[h..]), np::mdd(&v));
    let timing = days >= MIN_DAYS as f64 && v.len() >= MIN_TRADES;
    let rules = [("1_pnl_pos", total > 0.0), ("2_shift_p<=0.05", s.p <= 0.05), ("3_halves_pos", h1 > 0.0 && h2 > 0.0), ("4_mdd_shallower_than_shift_median", mdd > s.null_mdd)];
    let (sign, label) = chance(&tr, total);
    let of = |f: &dyn Fn(&Trade) -> bool| np::mean(&tr.iter().filter(|t| f(t)).map(|t| t.pnl).collect::<Vec<_>>());
    // By model: the one that gave the decision of the cycle which opened the trade (US: `for` of the decision a day before)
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
        "family_p" => s.p,      // the p for the M69 ledger (docs/m69_ledger.csv; M65, M66 §5 addition 4, item 16)
        "half1" => h1, "half2" => h2, "mdd_usd" => mdd, "rules" => J::Obj(rules.iter().map(|(k, x)| (k.to_string(), J::from(*x))).collect()), "pass" => timing && rules.iter().all(|r| r.1),
        "report_signflip_p" => sign, "report_perm_p" => label, "report_conf_hi_mean" => of(&|t| t.sure >= 4), "report_conf_lo_mean" => of(&|t| t.sure <= 2), "report_flip_pnl_usd" => np::sum(&tr.iter().map(|t| t.flip).collect::<Vec<_>>()),
        "by_llm" => by_llm, "ledger_minus_replay_usd" => gap};
    Ok(if us { out.with("by_group", by_group).with("ledger_replay_gap_flag", gap.abs() > 50.0) } else { out })
}

/// Comparison for proposal A (§3): per UTC day the sum of profit (with the rule − without); the 2.5–97.5 % interval of the mean difference per day from redrawing days. from, to = days (since 1970-01-01).
pub fn compare(with: &[Trade], without: &[Trade], from: i64, to: i64) -> Res<(f64, f64, f64)> {
    let mut d = vec![0.0; usize::try_from(to - from + 1).map_err(|_| "the span is the wrong way round")?];
    for (l, sign) in [(with, 1.0), (without, -1.0)] { for t in l { *d.get_mut((t.exit.div_euclid(DAY) - from) as usize).ok_or("an exit outside the sample span")? += sign * t.pnl } }
    let (n, mut r) = (d.len(), np::SplitMix64(20_261_227));
    if n == 0 { return Err("no days in the sample".into()) }
    let mut m: Vec<f64> = (0..10_000).map(|_| (0..n).map(|_| d[(r.next() % n as u64) as usize]).sum::<f64>() / n as f64).collect();
    m.sort_by(f64::total_cmp);
    Ok((d.iter().sum::<f64>() / n as f64, m[249], m[9_749]))
}
/// Proposal A: with the same decisions and quotes, once without the rule and once with it (both from empty hands). Exits after cut are left out as 'trades open at the cutoff'.
pub fn rule_a(js: &[J], m: &Market, cut: i64) -> Res<J> {
    let seq = replay::seq(js)?;
    let mut n = Blocked::default();
    let closed = |ev: Vec<J>| -> Res<Vec<Trade>> { Ok(trades(&ev)?.into_iter().filter(|t| t.exit <= cut).collect()) };
    let (without, with) = (closed(replay::coins(&seq, 0, m, None)?)?, closed(replay::coins(&seq, 0, m, Some(&mut n))?)?);
    let day = |t: i64| t.div_euclid(DAY);
    let (mean, lo, hi) = compare(&with, &without, day(seq.first().ok_or("no cycles")?.0), day(cut))?;
    let at = parse_iso(RULE_A_AT)?.div_euclid(1000);
    let late = seq.iter().map(|x| x.0).find(|t| *t > at);
    let after = match late {      // only trades entered in cycles after the registration (§3.1, 5)
        Some(t) => { let f = |l: &[Trade]| l.iter().filter(|x| x.entry > t).cloned().collect::<Vec<_>>(); let (a, b) = (f(&with), f(&without)); let (mean, lo, hi) = compare(&a, &b, day(t), day(cut))?;
            obj! {"from" => iso_ms(t), "mean_daily_diff_usd" => mean, "lo_2.5" => lo, "hi_97.5" => hi, "with" => side(&a), "without" => side(&b)} }
        None => J::Null,
    };
    Ok(obj! {"verdict" => if lo > 0.0 { "better" } else if hi < 0.0 { "worse" } else { "no difference seen" }, "cutoff" => iso_ms(cut), "mean_daily_diff_usd" => mean, "lo_2.5" => lo, "hi_97.5" => hi,
        "report" => obj! {"with" => side(&with), "without" => side(&without), "blocked_entries" => n.entries, "close_only_flips" => n.close_only, "cost_saved_usd" => cost(&without) - cost(&with), "after_registration" => after}})
}
fn cost(t: &[Trade]) -> f64 { np::sum(&t.iter().map(|x| x.cost).collect::<Vec<_>>()) }
fn side(t: &[Trade]) -> J { let v = pnl(t); obj! {"n_trades" => v.len() as i64, "pnl_usd" => np::sum(&v), "mdd_usd" => np::mdd(&v), "cost_usd" => cost(t)} }

/// One ledger folder. A broken chain or a broken line is an error when reading.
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
/// → (last line, exit code): 0 = pass, go on · 2 = fail, stop, or not yet time.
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
            let v = if us { v } else { v.with("recheck", obj! {"replay" => pair::replay_check(&kept, &m)?, "funding" => pair::funding_check(&kept, &m)?}) };      // counts whether the two defects of the recorder before 12-27 really happened (M61 §7)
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
