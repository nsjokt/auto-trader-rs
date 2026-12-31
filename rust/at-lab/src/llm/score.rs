//! Table and verdict of section 6 of the registered document. No result is shown before all answers are there, and a span measured once is not measured again.
use super::ask::{answer, todo, Job, GUESS};
use super::prompt::{cells, close, prompt, LABELS};
use super::raw::{Raw, DAY, HOUR, MIN};
use super::{confirm, guesses, jobs, select, Config, Rule, STEP};
use crate::ledger::replay::{self, Market};
use crate::ledger::{iso_ms, np, trades};
use crate::Res;
use at_jobs::ledger::book::{FEE, SLIP};
use at_jobs::ledger::collect::COINS;
use at_jobs::ledger::js::{prefix, J};
use at_jobs::ledger::judge::parse;
use at_jobs::obj;
use std::path::Path;

/// The five candidates (= names of the bundles added). base2 and noise are the yardstick for the measure itself.
pub const CANDS: [&str; 5] = ["trend", "momentum", "range", "flow", "relative"];
const MAX_FAIL: f64 = 0.03;
const MAX_MONTHS: usize = 3;
type Seq = Vec<(i64, J)>;

/// The value of cycle × coin = direction × (open 1 minute later → open 4 hours later) − the cost when the direction changes (fee + slippage per side). A failed decision is None and the earlier direction goes on (the ledger's 'hold').
pub fn values(seq: &[(i64, J)], m: &Market) -> Res<Vec<Option<f64>>> { turns(seq, |c, t| m.open(COINS[c], t + MIN).ok_or_else(|| format!("{} {} has no 1-minute bars", COINS[c], iso_ms(t + MIN)))) }
/// price(symbol, cycle) = the price dealt at in that cycle.
fn turns(seq: &[(i64, J)], price: impl Fn(usize, i64) -> Res<f64>) -> Res<Vec<Option<f64>>> {
    let (mut held, mut out) = ([0.0f64; 3], vec![]);
    for (t, dec) in seq {
        for (c, held) in held.iter_mut().enumerate() {
            let Some(d) = dec.some(COINS[c]) else { out.push(None); continue };
            let d = match d.str("direction")? { "long" => 1.0, "short" => -1.0, "flat" => 0.0, x => return Err(format!("unknown direction {x}")) };
            out.push(Some(d * (price(c, t + STEP)? / price(c, *t)? - 1.0) - (FEE + SLIP) * (d - *held).abs()));
            *held = d;
        }
    }
    Ok(out)
}
/// Differences (variant − base) of cells that both answered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap { pub mean: f64, pub p: f64, pub n: usize }
/// Mean and one-sided p (share of 0 or less among 10,000 means from redrawing days, seed 105).
pub fn gap(a: &[Option<f64>], b: &[Option<f64>], cycles: &[i64]) -> Res<Gap> {
    if a.len() != b.len() || a.len() != cycles.len() * COINS.len() { return Err("the numbers of cells differ".into()) }
    let mut days: Vec<(i64, f64, usize)> = vec![];
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        let (day, Some(x), Some(y)) = (cycles[i / COINS.len()].div_euclid(DAY), x, y) else { continue };
        if days.last().is_none_or(|d| d.0 != day) { days.push((day, 0.0, 0)) }
        if let Some(d) = days.last_mut() { d.1 += x - y; d.2 += 1 }
    }
    if days.is_empty() { return Err("no cells to compare".into()) }
    let mean = |l: &mut dyn Iterator<Item = &(i64, f64, usize)>| { let (s, n) = l.fold((0.0, 0), |a, d| (a.0 + d.1, a.1 + d.2)); s / n as f64 };
    let mut r = np::Rng::new(105);
    let low = (0..10_000).filter(|_| { let pick: Vec<_> = days.iter().map(|_| days[r.below(days.len() as u32)]).collect(); mean(&mut pick.iter()) <= 0.0 }).count();
    Ok(Gap { mean: mean(&mut days.iter()), p: low as f64 / 10_000.0, n: days.iter().map(|d| d.2).sum() })
}

/// What one variant gave in the selection span. fail = share of failed answers, rule = profit of the simple code rule that sees only the same bundle.
#[derive(Clone, Debug)]
pub struct Got { pub name: String, pub fail: f64, pub gap: Gap, pub pnl: f64, pub rule: f64 }
/// Passes 1–3. (1) mean difference > 0 and p < 0.01 (2) larger than the wobble and the noise (3) profit better than base and the simple rule.
pub fn passes(g: &Got, base2: &Gap, noise: &Gap, base_pnl: f64) -> [bool; 3] { [helps(&g.gap), g.gap.mean > base2.mean.abs() && g.gap.mean > noise.mean, g.pnl > base_pnl && g.pnl > g.rule] }
fn helps(g: &Gap) -> bool { g.mean > 0.0 && g.p < 0.05 / CANDS.len() as f64 }
/// Verdict of the selection span → (words, the variant that goes on to the confirmation span). refs = (share failed of base, base2, noise), months = months guessed right.
pub fn pick(refs: (f64, &Got, &Got), base_pnl: f64, l: &[Got], months: usize) -> (&'static str, Option<String>) {
    let (base, b2, noise) = refs;
    if [base, b2.fail, noise.fail].iter().any(|f| *f > MAX_FAIL) { return ("unknown — of the yardsticks (base, base2, noise) more than 3% of the answers failed", None) }
    if helps(&noise.gap) { return ("void — a meaningless value came out as 'helps' too", None) }
    let best = l.iter().filter(|g| g.fail <= MAX_FAIL && passes(g, &b2.gap, &noise.gap, base_pnl) == [true; 3]).min_by(|a, b| a.gap.p.total_cmp(&b.gap.p).then(b.gap.mean.total_cmp(&a.gap.mean)));
    match best { None => ("adopted 0", None), Some(_) if months > MAX_MONTHS => ("on hold — it guessed the month of the masked data", None), Some(g) => ("passed the selection span", Some(g.name.clone())) }
}
/// The verdict of the confirmation span (pass 4).
pub fn confirmed(fail: f64, g: &Gap, pnl: f64, base_pnl: f64) -> &'static str { if fail > MAX_FAIL { "unknown — more than 3% of the answers failed" } else if g.mean > 0.0 && g.p < 0.05 && pnl > 0.0 && pnl > base_pnl { "pass" } else { "fail" } }

/// Saved answers → decisions per symbol and cycle (failed = null).
fn decisions(dir: &Path, jobs: &[Job]) -> Res<Seq> {
    jobs.iter().map(|j| {
        let a = answer(dir, &j.name, j.cycle)?.ok_or_else(|| format!("{} {} has no answer", j.name, iso_ms(j.cycle)))?;
        let (d, who) = (parse(&a, &LABELS).0, a.get("labels").ok_or("no labels")?);
        Ok((j.cycle, J::Obj(LABELS.iter().map(|l| Ok((who.str(l)?.to_string(), d.get(l).cloned().ok_or("shape of the decisions")?))).collect::<Res<_>>()?)))
    }).collect()
}
/// The simple code rule that sees only the same bundle (4h bars). The registered document has no frame for the exit, so trend's is used for all.
pub fn rule(cfg: &Config, raw: &Raw, name: &str, t: i64) -> Res<J> {
    let b = cfg.bundle(name)?;
    COINS.iter().enumerate().map(|(c, coin)| {
        let x = cells(b, raw, c, t)?;
        let last = |k: &str| x.get(k).and_then(|v| v.arr().last()).and_then(J::n).ok_or_else(|| format!("no {k}"));
        let s = match name {
            "trend" => if x.str("supertrend_4h")? == "up" { 1.0 } else { -1.0 },
            "momentum" => last("macd_hist_pct_4h")?,
            "range" => match x.num("bb_pos_4h")? { p if p > 0.8 => 1.0, p if p < 0.2 => -1.0, _ => 0.0 },
            "flow" => -last("funding_pct")?,
            "relative" => x.get("vs_avg_pct").ok_or("no vs_avg_pct")?.num("7d")?,
            _ => side(b.rule.as_ref().ok_or_else(|| format!("{name}: no simple rule"))?, &x).map_err(|e| format!("{name}: rule: {e}"))?,
        };
        let (d, mode) = if s > 0.0 { ("long", "trend") } else if s < 0.0 { ("short", "trend") } else { ("flat", "flat") };
        Ok((coin.to_string(), obj! {"direction" => d, "mode" => mode, "confidence" => 3i64}))
    }).collect::<Res<_>>().map(J::Obj)
}
fn side(r: &Rule, x: &J) -> Res<f64> {
    let v = r.cell.split('.').try_fold(x, |j, k| j.get(k)).ok_or_else(|| format!("no cell {} — cells there are: {}", r.cell, x.obj().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(" · ")))?;
    let v = if let J::Arr(l) = v { l.last().ok_or("empty list")? } else { v };
    let hit = |(op, w): &(char, String)| if *op == '=' { v.s().map(|s| s == w).ok_or_else(|| format!("{} is no text", r.cell)) } else {
        let (a, b) = (v.n().ok_or_else(|| format!("{} is not a number", r.cell))?, w.parse::<f64>().map_err(|e| format!("{w}: {e}"))?);
        Ok(if *op == '>' { a > b } else { a < b })
    };
    match (hit(&r.long)?, hit(&r.short)?) { (true, true) => Err("the long and the short condition hold together".into()), (l, s) => Ok(f64::from(l) - f64::from(s)) }
}
/// Cycles of the last 2 years on which simple rules are measured. The two registered spans (2026-11, 12) are not looked at.
pub fn past() -> Vec<i64> { (1..=4380).rev().map(|k| select()[0] - (k + 1) * STEP).collect() }
/// One trial bundle: can every prompt be built · the values the model would see · how the simple rule did in the past (for reference).
pub fn check(cfg: &Config, raw: &Raw, name: &str) -> Res<String> {
    let (b, v, t) = (cfg.bundle(name)?, cfg.variant(name)?, select()[0]);
    let n = jobs(cfg, raw, v, &[select(), confirm()].concat())?.len();
    let more = prompt(cfg, v, t, raw)?.chars().count();
    rule(cfg, raw, name, t)?;      // if the rule points to a cell that does not exist it stops here — not mixed with 'cannot be measured' below (too little data)
    let mut out = format!("== {name}\nnote: {}\nvalues the model will see (cycle {})\n", b.note, iso_ms(t));
    for (c, coin) in COINS.iter().enumerate() { out += &format!("  {coin} {}\n", cells(b, raw, c, t)?.compact()) }
    Ok(out + &format!("all {n} questions can be made · {more} characters each\n{}", history(cfg, raw, name, &past())?))
}
/// Mean per 4 hours when the rule is followed. Trades count as one hour late; fee and slippage are in, funding is not.
pub fn history(cfg: &Config, raw: &Raw, name: &str, cycles: &[i64]) -> Res<String> {
    let (mut seq, mut bad): (Seq, Vec<String>) = (vec![], vec![]);
    for t in cycles { seq.push((*t, rule(cfg, raw, name, *t).unwrap_or_else(|e| { bad.push(e); J::Null }))) }      // cycles without a result are counted, and with many of them it is 'cannot be measured' below
    if bad.len() as f64 > MAX_FAIL * cycles.len() as f64 { return Ok(format!("simple rule: could not measure — of {} cycles {} have no data (first reason: {})", cycles.len(), bad.len(), bad[0])) }
    let price = |c: usize, t: i64| close(&raw.coins[c].h1, t.div_euclid(HOUR) * HOUR + HOUR);
    let long: Seq = seq.iter().map(|(t, d)| (*t, if *d == J::Null { J::Null } else { J::Obj(COINS.iter().map(|c| (c.to_string(), obj! {"direction" => "long"})).collect()) })).collect();
    let (a, hold) = (turns(&seq, price)?, turns(&long, price)?);
    let zero = vec![Some(0.0); a.len()];
    let (g, h) = (gap(&a, &zero, cycles)?, gap(&a, &hold, cycles)?);
    let busy = seq.iter().flat_map(|(_, d)| COINS.iter().filter_map(|c| d.some(c))).filter(|d| d.str("direction").is_ok_and(|d| d != "flat")).count();
    Ok(format!("simple rule ({} ~ {}, for reference): mean of {:+.4}% every 4 hours (after costs, chance of luck {:.3}) · {:+.4}% more than always long ({:.3}) · holding {:.0}% of the time · cycles without an answer {}\n  counted as filled an hour late, without funding. Changing the rule again and again gives a good value by luck — after picking one, look again at new data",
        &iso_ms(cycles[0])[..10], &iso_ms(cycles[cycles.len() - 1])[..10], 100.0 * g.mean, g.p, 100.0 * h.mean, h.p, 100.0 * busy as f64 / g.n as f64, bad.len()))
}
/// Profit by the same rules as the ledger (closed trades).
fn pnl(seq: &Seq, m: &Market) -> Res<(f64, usize)> { let t = trades(&replay::coins(seq, 0, m, None)?)?; Ok((np::sum(&t.iter().map(|x| x.pnl).collect::<Vec<_>>()), t.len())) }
fn fails(v: &[Option<f64>]) -> f64 { v.iter().filter(|x| x.is_none()).count() as f64 / v.len() as f64 }
/// Guesses: (months right, symbols right).
fn guessed(dir: &Path, jobs: &[Job]) -> Res<(usize, usize)> {
    let (mut months, mut coins) = (0, 0);
    for j in jobs {
        let a = answer(dir, GUESS, j.cycle)?.ok_or("no answer to the guess")?;
        let text = a.str("response")?;
        let g = text.find('{').and_then(|i| prefix(&text[i..]).ok()).map_or(J::Null, |x| x.0);      // an answer that cannot be read = not guessed
        let when = iso_ms(j.cycle - STEP);      // the question was the month of the last bar — for the 00:02 cycle of the 1st, the last bar lies in the month before
        months += (g.get("year").and_then(J::i) == when[..4].parse().ok() && g.get("month").and_then(J::i) == when[5..7].parse().ok()) as usize;
        for l in LABELS { coins += (g.get(l).and_then(J::s).is_some_and(|c| c.to_uppercase().starts_with(a.get("labels").and_then(|x| x.get(l)).and_then(J::s).unwrap_or("?")))) as usize }
    }
    Ok((months, coins))
}

/// What measuring needs. dir = answers, out = where results go, market = called only when all answers are there.
pub struct Ask<'a> { pub cfg: &'a Config, pub raw: &'a Raw, pub dir: &'a Path, pub out: &'a Path, pub market: &'a dyn Fn() -> Res<Market> }
/// The variant that passed the selection span.
pub fn picked(out: &Path) -> Res<Option<String>> { let p = out.join("select.json"); if !p.exists() { return Ok(None) } at_jobs::ledger::js::parse(&std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?).map(|j| j.some("picked").and_then(J::s).map(String::from)) }
fn save(p: &Path, r: J) -> Res<(String, i32)> {
    let word = r.str("verdict")?.to_string();
    at_ops::replace(p, &r.indented())?;      // shown after it is written — so that it cannot be measured again after a look
    println!("{}", r.indented());
    Ok((format!("verdict: {word} → {}", p.display()), if word.starts_with("pass") { 0 } else { 2 }))
}
/// → (last line, exit code): 0 = pass · 2 = any other verdict, not yet.
pub fn score(a: &Ask, second: bool) -> Res<(String, i32)> {
    let file = a.out.join(if second { "confirm.json" } else { "select.json" });
    if file.exists() { return Err(format!("already measured → {} (a span is used only once — no measuring again to pick)", file.display())) }
    let (cycles, names) = if second {
        let p = picked(a.out)?.ok_or("the confirmation span stays closed — no variant has passed the selection span")?;
        (confirm(), vec!["base".to_string(), p])
    } else { (select(), a.cfg.variants.iter().map(|v| v.name.clone()).collect()) };
    let asked = names.iter().map(|n| jobs(a.cfg, a.raw, a.cfg.variant(n)?, &cycles)).collect::<Res<Vec<_>>>()?;
    let guess = if second { vec![] } else { guesses(a.cfg, a.raw)? };
    let (all, mut left) = (asked.iter().map(Vec::len).sum::<usize>() + guess.len(), todo(a.dir, &guess)?.len());
    for j in &asked { left += todo(a.dir, j)?.len() }
    if left > 0 { return Ok((format!("not yet: {}/{all} answers — the P&L is not counted before all are there", all - left), 2)) }
    let m = (a.market)()?;
    let mut got = vec![];
    for (n, j) in names.iter().zip(&asked) { let s = decisions(a.dir, j)?; got.push((n.clone(), values(&s, &m)?, pnl(&s, &m)?)) }
    let (base, base_pnl) = (got[0].1.clone(), got[0].2 .0);
    if names[0] != "base" { return Err("the first variant is not base".into()) }
    let row = |g: &Got, trades: usize| obj! {"fail_rate" => g.fail, "mean_diff" => g.gap.mean, "p" => g.gap.p, "pairs" => g.gap.n as i64, "pnl_usd" => g.pnl, "trades" => trades as i64};
    let mut rows = obj! {"base" => obj! {"fail_rate" => fails(&base), "pnl_usd" => base_pnl, "trades" => got[0].2 .1 as i64}};
    let head = obj! {"from" => iso_ms(cycles[0]), "to" => iso_ms(cycles[cycles.len() - 1]), "cycles" => cycles.len() as i64};
    let mut l: Vec<(Got, usize)> = vec![];
    for (n, v, (p, k)) in &got[1..] {
        let rule = if !second && CANDS.contains(&n.as_str()) { pnl(&cycles.iter().map(|t| Ok((*t, rule(a.cfg, a.raw, n, *t)?))).collect::<Res<Seq>>()?, &m)?.0 } else { 0.0 };      // base2, noise and the confirmation span are not compared with the simple rule
        l.push((Got { name: n.clone(), fail: fails(v), gap: gap(v, &base, &cycles)?, pnl: *p, rule }, *k));
    }
    if second {
        let (g, k) = &l[0];
        rows.set(&g.name, row(g, *k));
        let fail = g.fail.max(fails(&base));
        return save(&file, obj! {"verdict" => confirmed(fail, &g.gap, g.pnl, base_pnl), "variant" => g.name.as_str()}.merge(head).with("table", rows));
    }
    let of = |n: &str| l.iter().map(|x| &x.0).find(|g| g.name == n).ok_or_else(|| format!("no {n}"));
    let (b2, noise, (months, coins)) = (of("base2")?, of("noise")?, guessed(a.dir, &guess)?);
    let cands = CANDS.iter().map(|n| of(n).cloned()).collect::<Res<Vec<_>>>()?;
    let (word, best) = pick((fails(&base), b2, noise), base_pnl, &cands, months);
    for (g, k) in &l {
        let r = row(g, *k);
        rows.set(&g.name, if CANDS.contains(&g.name.as_str()) { let [c1, c2, c3] = passes(g, &b2.gap, &noise.gap, base_pnl); r.with("rule_pnl_usd", g.rule).with("1_better_p", c1).with("2_above_noise", c2).with("3_pnl", c3).with("known", g.fail <= MAX_FAIL) } else { r });
    }
    save(&file, obj! {"verdict" => word, "picked" => best}.merge(head).with("guess", obj! {"asked" => guess.len() as i64, "months_right" => months as i64, "coins_right" => coins as i64}).with("table", rows))
}
