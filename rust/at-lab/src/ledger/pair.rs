//! Compares M65 (shown its holdings) and M66 (SNS) with M61 in pairs — docs/2026-12-11-m65-live-judge-pos-prereg.md §3 and §5. Both ledgers are valued again at every cycle, and the difference D is redrawn in 7-day blocks.
//! The checks before a verdict (chain, anchors, comparison with a replay) are here too.
use super::replay::{self, Market};
use super::{at, cycle_ms, iso_ms, judged, kind, np, since, start, stopped, until, Ask, Ledger, STEP};
use crate::Res;
use at_data::sha::sha256;
use at_jobs::ledger::book::{broken, lines, settle, tail_hash, Pos, FEE, GENESIS, M, NOTIONAL, SLIP};
use at_jobs::ledger::collect::COINS;
use at_jobs::ledger::js::J;
use at_jobs::ledger::judge;
use at_jobs::obj;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const FILES: [&str; 4] = ["snapshots.jsonl", "judgments.jsonl", "events.jsonl", "attempts.jsonl"];
const N90: usize = 540;
const N_LAST: usize = 1_044;      // when too few pairs are there, extended by 7 days at a time up to day 174 (§5, addition of 12-14, item 5)
const WEEK: usize = 42;
const LAG: usize = 2;      // an exit right before the cutoff is written in the next cycle — the verdict waits until two more cycles are recorded (§5 addition 4, item 11)
/// First cycle after the recorder was corrected on 12-27. What lies before (when missing 1m bars and funding went unnoticed) is left out in the sensitivity check and written apart (§3 stop, void).
const FIXED: &str = "2026-12-27T04:02:00+00:00";

// ── checks before a verdict ──
/// Is the chain unbroken · are the anchor hashes in the chain in order · is a cycle written twice? An empty list = pass.
pub fn integrity(dir: &Path) -> Res<Vec<String>> {
    let (mut bad, mut chain, mut cycles) = (vec![], BTreeMap::new(), vec![]);
    for n in FILES {
        let r = match lines(&dir.join(n)) { Ok(r) => r, Err(e) => { bad.push(e); continue } };
        if let Some(i) = broken(&r) { bad.push(format!("{n}: the chain is broken (line {})", i + 1)) }
        if n == "judgments.jsonl" { for j in &r { cycles.push(j.str("cycle")?.to_string()) } }
        if !r.is_empty() { chain.insert(n, r.iter().map(|x| x.get("hash").and_then(J::s).unwrap_or("").to_string()).collect::<Vec<_>>()); }      // a line without a hash is caught above as a broken chain
    }
    let p = dir.join("anchors.txt");
    let mut last: BTreeMap<&str, usize> = BTreeMap::new();
    for l in read(&p)?.unwrap_or_default().lines() {
        let w: Vec<&str> = l.split_whitespace().collect();      // date file [number of lines] hash (no number of lines before 12-18)
        let (3 | 4, Some(name), Some(h)) = (w.len(), w.get(1), w.last()) else { bad.push(format!("anchors.txt: odd format {l:?}")); continue };
        let Some(name) = FILES.iter().find(|f| *f == name) else { bad.push(format!("anchors.txt: unknown file {name}")); continue };
        if *h == GENESIS { continue }
        let Some(k) = chain.get(name).and_then(|c| c.iter().position(|x| x == h)) else { bad.push(format!("{name}: the hash of anchor {} is not in the chain", w[0])); continue };
        if w.len() == 4 && w[2].parse() != Ok(k + 1) { bad.push(format!("{name}: line count {1} of anchor {0} ≠ place of the hash {2}", w[0], w[2], k + 1)) }
        let was = last.insert(name, k).unwrap_or(0);
        if k < was { bad.push(format!("{name}: the order goes back at anchor {}", w[0])) }
    }
    if cycles.iter().collect::<BTreeSet<_>>().len() != cycles.len() { bad.push("judgments.jsonl: the same cycle twice".into()) }
    Ok(bad)
}
fn read(p: &Path) -> Res<Option<String>> { match std::fs::read_to_string(p) { Ok(t) => Ok(Some(t)), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None), Err(e) => Err(format!("{}: {e}", p.display())) } }

/// Has anchors.txt only been appended to in git's history · does the present file continue it · is the tip of branch anchors equal to the remote? When the remote cannot be seen it is not a pass.
pub fn anchor_history(root: &Path, dirs: &[&Path]) -> Res<Vec<String>> {
    let git = |a: &[&str]| at_ops::run(std::process::Command::new("git").arg("-C").arg(root).args(a));
    let (mut bad, mut any) = (vec![], false);
    for d in dirs {
        let Some(now) = read(&d.join("anchors.txt"))? else { continue };
        any = true;
        let name = d.file_name().unwrap_or_default().to_string_lossy();
        let rel = format!("data/{name}/anchors.txt");
        for r in ["main", "anchors"] {
            let mut was = String::new();
            for c in git(&["rev-list", "--reverse", r, "--", &rel])?.split_whitespace() {
                let t = git(&["show", &format!("{c}:{rel}")])?;
                if !t.starts_with(&was) { bad.push(format!("{name}/anchors.txt: in the history of {r}, {} deletes or changes earlier lines", &c[..7])) }
                was = t;
            }
            if !now.starts_with(&was) { bad.push(format!("{name}/anchors.txt: the file of now does not continue the history of {r}")) }
        }
    }
    if any {
        let tip = git(&["rev-parse", "--verify", "refs/heads/anchors"])?;
        if git(&["ls-remote", "origin", "refs/heads/anchors"])?.split_whitespace().next() != Some(tip.trim()) { bad.push("the end of the anchors branch differs from origin".into()) }
    }
    Ok(bad)
}

fn positions(ev: &[J]) -> Res<BTreeMap<String, Pos>> { ev.iter().filter(|e| kind(e) == "entry").map(|e| { let p = Pos::read(e.get("position").ok_or("an entry line has no position")?)?; Ok((p.trade_id.clone(), p)) }).collect() }
fn near(x: Option<f64>, y: f64) -> bool { x.is_some_and(|x| (x - y).abs() <= 1e-9 * y.abs().max(1.0)) }
/// Computes the recorded exits again from 1m bars and compares (§5 addition 2, item 7) — holdings (state.json) are outside the chain, so the chain alone cannot catch them. An empty list = pass.
pub fn replay_check(ev: &[J], m: &Market) -> Res<Vec<String>> {
    let (mut bad, mut open) = (vec![], positions(ev)?);
    for e in ev.iter().filter(|e| kind(e) == "exit") {
        let id = e.str("trade_id")?;
        let Some(p) = open.remove(id) else { bad.push(format!("{id}: no entry record, or closed twice")); continue };
        let (t, px, why) = (e.int("exit_ms")?, e.num("exit_px")?, e.str("reason")?);
        if !near(m.open(&p.coin, p.entry_ms), p.entry_px) { bad.push(format!("{id}: the entry price differs from the open of that minute")) }
        let path = |until: i64| settle(&p, m.cut(&p.coin, p.entry_ms, until), until);
        let ok = if why == "signal" { path(t)?.is_ok() && near(m.open(&p.coin, t), px) }      // exit by decision = the open of that minute, and no other exit may have come before it
            else { path(t + M)?.is_err_and(|x| x.ms == t && x.why == why && near(Some(x.px), px)) };
        if !ok { bad.push(format!("{id}: the exit ({why} @ {}) differs from the 1-minute replay", iso_ms(t))) }
        if (p.gross(px) - NOTIONAL * (FEE + SLIP) * 2.0 - e.num("funding_usd")? - e.num("pnl_usd")?).abs() > 1e-6 { bad.push(format!("{id}: the P&L differs from the recalculation")) }
    }
    for c in open.values().map(|p| &p.coin).collect::<BTreeSet<_>>() { let n = open.values().filter(|p| p.coin == *c).count(); if n > 1 { bad.push(format!("{c}: {n} holdings without an exit")) } }
    Ok(bad)
}
/// Difference between the funding written at the exit and the funding fetched again (only reported — the verdict uses the written value).
pub fn funding_check(ev: &[J], m: &Market) -> Res<J> {
    let (pos, mut diff, mut missing) = (positions(ev)?, vec![], 0);
    for e in ev.iter().filter(|e| kind(e) == "exit") {
        let Some(p) = pos.get(e.str("trade_id")?) else { continue };      // replay_check says so
        missing += (e.get("funding_missing") == Some(&true.into())) as i64;
        diff.push(e.num("funding_usd")? - NOTIONAL * p.dir as f64 * m.rate(&p.coin, p.entry_ms, e.int("exit_ms")?)?);
    }
    Ok(obj! {"n" => diff.len() as i64, "missing" => missing, "sum_diff_usd" => diff.iter().sum::<f64>(), "max_abs_diff_usd" => diff.iter().fold(0.0f64, |a, x| a.max(x.abs()))})
}
/// Fingerprint of the verdict's inputs: hashes at the ledgers' tails and sha256 of the quote files.
pub fn fingerprint(ledgers: &[&Ledger], cache: &Path) -> Res<J> {
    let (mut tails, mut files) = (obj! {}, obj! {});
    for l in ledgers { for n in FILES { tails.set(&format!("{}/{n}", l.dir.file_name().unwrap_or_default().to_string_lossy()), tail_hash(&lines(&l.dir.join(n))?)?) } }
    let mut v = at_ops::ls(cache)?;
    v.sort();
    for p in v { files.set(&p.file_name().unwrap_or_default().to_string_lossy(), sha256(&std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?)) }
    Ok(obj! {"ledger_tail" => tails, "cache_sha256" => files})
}

// ── values and verdict ──
/// One trade entered (if closed, with exit time and the ledger's profit).
#[derive(Clone, Debug)]
pub struct Trip { pub pos: Pos, pub out: Option<Exit> }
#[derive(Clone, Debug)]
pub struct Exit { pub ms: i64, pub pnl: f64, pub cost: f64, pub why: String }
pub fn trips(ev: &[J]) -> Res<Vec<Trip>> {
    let mut l: Vec<Trip> = ev.iter().filter(|e| kind(e) == "entry").map(|e| Ok(Trip { pos: Pos::read(e.get("position").ok_or("an entry line has no position")?)?, out: None })).collect::<Res<_>>()?;
    for e in ev.iter().filter(|e| kind(e) == "exit") {
        let id = e.str("trade_id")?;
        l.iter_mut().find(|t| t.pos.trade_id == id).ok_or_else(|| format!("{id}: an exit without an entry record"))?.out = Some(Exit { ms: e.int("exit_ms")?, pnl: e.num("pnl_usd")?, cost: e.num("cost_usd")?, why: e.str("reason")?.into() });
    }
    Ok(l)
}
/// Value of a ledger at that time = profit of closed trades + open holdings [unrealized − round-trip cost − funding so far].
pub fn value(l: &[Trip], t: i64, m: &Market) -> Res<f64> {
    l.iter().filter(|x| x.pos.entry_ms < t).try_fold(0.0, |v, x| Ok(v + match &x.out {
        Some(o) if o.ms <= t => o.pnl,
        _ => x.pos.gross(m.open(&x.pos.coin, t).ok_or_else(|| format!("{} {} no 1-minute bars", x.pos.coin, iso_ms(t)))?) - NOTIONAL * (FEE + SLIP) * 2.0 - NOTIONAL * x.pos.dir as f64 * m.rate(&x.pos.coin, x.pos.entry_ms, t)?,
    }))
}
/// The ledger's value at every cycle.
fn values(l: &[Trip], cycles: &[i64], m: &Market) -> Res<Vec<f64>> { cycles.iter().map(|t| value(l, *t, m)).collect() }
pub fn gaps(a: &[f64], b: &[f64]) -> Vec<f64> { a.windows(2).zip(b.windows(2)).map(|(a, b)| (a[1] - a[0]) - (b[1] - b[0])).collect() }

/// 10,000 sums from redrawing non-overlapping blocks of `days` days (scaled to the original number of cycles).
pub fn boot(d: &[f64], days: usize, seed: u32) -> Vec<f64> {
    let blocks: Vec<(f64, usize)> = d.chunks(days * 6).map(|b| (np::sum(b), b.len())).collect();
    let mut r = np::Rng::new(seed);
    (0..10_000).map(|_| { let k: Vec<(f64, usize)> = blocks.iter().map(|_| blocks[r.below(blocks.len() as u32)]).collect(); np::sum(&k.iter().map(|x| x.0).collect::<Vec<_>>()) * d.len() as f64 / k.iter().map(|x| x.1).sum::<usize>() as f64 }).collect()
}
/// Cutoff in cycles: 540 when both ledgers decided in 70 % or more within 90 days, otherwise 7 days more at a time up to where it is first reached. Looks only at cycles that were recorded.
pub fn cutoff_n(both: &[bool]) -> Option<usize> { (N90..=N_LAST).step_by(WEEK).take_while(|n| both.len() >= *n).find(|n| both[..*n].iter().filter(|x| **x).count() as f64 / *n as f64 >= 0.70) }
/// The three conditions of §3 and the label. own = this ledger's own profit.
pub fn decide(d: &[f64], own: f64, seed: u32) -> J {
    let b = boot(d, 7, seed);
    let (lb, h) = (np::percentile(&b, 5.0), d.len() / 2);
    let (first, second) = (np::sum(&d[..h]), np::sum(&d[h..]));
    let (c1, c2, c3) = (lb > 0.0, first > 0.0 && second > 0.0, own > 0.0);
    obj! {"verdict" => match (c1 && c2, c3) { (true, true) => "pass", (true, false) => "passes relative, fails absolute", _ => "fail" }, "sum_d" => np::sum(d), "lb95_7d" => lb, "first_half" => first, "second_half" => second, "own_pnl" => own,
        "p_boot" => b.iter().filter(|x| **x <= 0.0).count() as f64 / b.len() as f64,      // the p for the M69 ledger (§5 12-14, item 1) — not a condition of the verdict
        "c1_lb" => c1, "c2_halves" => c2, "c3_own" => c3}
}

fn meta(s: &J) -> Option<&J> { s.get("snapshot")?.some("bluesky_meta") }
fn delivered(s: &J) -> bool { meta(s).and_then(|m| m.get("delivered")) == Some(&true.into()) }
/// M66 'treatment not delivered — void' (§5 12-14, item 4): among cycles with a decision fewer than 80 % were delivered, or 24 cycles in a row got nothing.
pub fn undelivered(js: &[J], snaps: &[J]) -> Res<J> {
    let got: BTreeSet<&str> = snaps.iter().filter(|s| delivered(s)).filter_map(|s| s.get("cycle").and_then(J::s)).collect();
    let (mut n, mut yes, mut run, mut most) = (0i64, 0i64, 0i64, 0i64);
    for j in js.iter().filter(|j| judged(j)) { n += 1; if got.contains(j.str("cycle")?) { yes += 1; run = 0 } else { run += 1; most = most.max(run) } }
    if n == 0 { return Err("not one cycle has a decision".into()) }
    let ratio = yes as f64 / n as f64;
    Ok(obj! {"judged" => n, "delivered_ratio" => ratio, "max_undelivered_run" => most, "void" => ratio < 0.8 || most >= 24})
}

/// The verdict. Ok(Err(text)) = not yet time, or no verdict.
pub fn judge(a: &Ask, l: &Ledger, (js, ev): (Vec<J>, Vec<J>), t0: i64, out: &Path) -> Res<Result<J, String>> {
    let base = Ledger::read(a.data.join("live_judge"))?;
    if start(&base.js, false)? != Some(t0) { return Err("the new clock of the base ledger (M61) differs from this ledger's".into()) }
    let (bjs, bev) = since(&base.js, &base.ev, t0)?;
    let Some(first) = js.iter().find(|j| judged(j)).map(at).transpose()? else { return Ok(Err("not yet: not one usable decision".into())) };
    let end = |l: &[J]| l.last().map(at).transpose().map(|t| t.unwrap_or(first));
    let have = ((end(&js)?.min(end(&bjs)?) - first).div_euclid(STEP) + 1).max(0) as usize;
    let ok = |l: &[J]| -> Res<BTreeSet<i64>> { l.iter().filter(|j| judged(j)).map(at).collect() };
    let (x, y) = (ok(&js)?, ok(&bjs)?);
    let both: Vec<bool> = (0..have.saturating_sub(1 + LAG)).map(|k| { let t = first + k as i64 * STEP; x.contains(&t) && y.contains(&t) }).collect();
    let Some(n) = cutoff_n(&both) else {
        return Ok(Err(if both.len() >= N_LAST { "no verdict: up to day 174 the cycles in which both ledgers decided stayed below 70%".into() } else { format!("not yet: {} on, {have} cycles written — the verdict needs {} of them and both ledgers deciding in at least 70%", iso_ms(first), N90 + 1 + LAG) }));
    };
    if stopped(&bjs, &bev, a.now, false)? { return Ok(Err("no verdict: the base ledger (M61) was stopped at the operation check".into())) }
    let bad = anchor_history(&a.root, &[&l.dir, &base.dir])?;
    if !bad.is_empty() { return Err(format!("anchor history failed — verdict withheld: {}", bad.join(" · "))) }
    let cycles: Vec<i64> = (0..=n as i64).map(|k| first + k * STEP).collect();
    let (from, to) = (cycles[0], cycles[n]);
    let cache = out.join("eval_cache");
    let m = replay::load_coins(a.get, &cache, from, to + M)?;
    let (ev, bev) = (until(ev, to)?, until(bev, to)?);
    let mut bad = replay_check(&ev, &m)?;
    bad.extend(replay_check(&bev, &m)?);
    if !bad.is_empty() { return Err(format!("{} written trades differ from the 1-minute replay — verdict withheld: {}", bad.len(), bad[..bad.len().min(20)].join(" · "))) }
    let (mv, r) = measure(&a.which, l, &base, ev, bev, &cycles, &m)?;
    let mut r = r.with("inputs", fingerprint(&[l, &base], &cache)?);
    if a.which == "sns" {      // M65 and M66 share a baseline — how much did the two differences move together (§5 addition 4, item 11)
        let pos = Ledger::read(a.data.join("live_judge_pos"))?;
        let v = values(&trips(&until(since(&pos.js, &pos.ev, t0)?.1, to)?)?, &cycles, &m)?;
        let rep = r.get("report_only").cloned().ok_or("no report field")?;
        r.set("report_only", rep.with("corr_with_m65_d", corr(&mv.0, &gaps(&v, &mv.1))));
    }
    Ok(Ok(r))
}
/// The computation once the cutoff is fixed. → ((difference D per cycle, value of the baseline ledger), verdict and report)
pub fn measure(which: &str, l: &Ledger, base: &Ledger, ev: Vec<J>, bev: Vec<J>, cycles: &[i64], m: &Market) -> Res<((Vec<f64>, Vec<f64>), J)> {
    let (from, to, n) = (cycles[0], cycles[cycles.len() - 1], cycles.len() - 1);
    let rows = |l: &Ledger, n: &str| -> Res<Vec<J>> { let mut v = vec![]; for r in lines(&l.dir.join(n))? { if (from..=to).contains(&at(&r)?) { v.push(r) } } Ok(v) };
    let one = |l: &Ledger, ev: Vec<J>| -> Res<Side> { let trips = trips(&ev)?; Ok(Side { v: values(&trips, cycles, m)?, trips, ev, js: rows(l, "judgments.jsonl")?, snaps: rows(l, "snapshots.jsonl")?, tries: rows(l, "attempts.jsonl")? }) };
    let (x, y) = (one(l, ev)?, one(base, bev)?);
    let sns = which == "sns";
    let (d, seed) = (gaps(&x.v, &y.v), if sns { 66 } else { 65 });
    let mut r = obj! {"verdict" => "", "first" => iso_ms(from), "cutoff" => iso_ms(to), "n_cycles" => n as i64, "seed" => seed as i64}.merge(decide(&d, x.v[n] - x.v[0], seed));
    let mut rep = reports(&d, cycles, &x, &y, m, seed)?;
    rep.set("m61_open_at_start", trips_open(&base.ev, from)?);
    if sns {
        // Not a rule that stops on results: it keeps a verdict without a delivered treatment from being read
        let u = undelivered(&x.js, &x.snaps)?;
        if u.get("void") == Some(&true.into()) { r.set("verdict", "the treatment did not get through — void") }
        r.set("sns_void", u);
        rep.set("sns", posts(&d, cycles, &x.snaps)?);
        rep.set("note", "M65 and M66 are judged against the same baseline, one-sided 5% each — the chance that one of the two passes by luck is about 10%");
    }
    Ok(((d, y.v), r.with("report_only", rep)))
}

// ── only reported (no part of the verdict, not used to save a fail) ──
struct Side { v: Vec<f64>, trips: Vec<Trip>, ev: Vec<J>, js: Vec<J>, snaps: Vec<J>, tries: Vec<J> }
fn trips_open(ev: &[J], t: i64) -> Res<i64> { Ok(trips(ev)?.iter().filter(|x| x.pos.entry_ms < t && x.out.as_ref().is_none_or(|o| o.ms > t)).count() as i64) }
fn corr(a: &[f64], b: &[f64]) -> Option<f64> {
    let (x, y) = (np::mean(a)?, np::mean(b)?);
    let s = |f: &dyn Fn(usize) -> f64| (0..a.len()).map(f).sum::<f64>();
    let (xy, xx, yy) = (s(&|i| (a[i] - x) * (b[i] - y)), s(&|i| (a[i] - x).powi(2)), s(&|i| (b[i] - y).powi(2)));
    (xx > 0.0 && yy > 0.0).then(|| xy / (xx * yy).sqrt())
}
fn sign(d: &J) -> Res<f64> { match d.str("direction")? { "long" => Ok(1.0), "short" => Ok(-1.0), "flat" => Ok(0.0), x => Err(format!("unknown direction {x}")) } }
/// Cycle → its line.
fn by_cycle(l: &[J]) -> Res<BTreeMap<i64, &J>> { l.iter().map(|j| Ok((at(j)?, j))).collect() }
fn some(d: Option<&J>, c: &str) -> Option<J> { d.and_then(|j| j.get("decisions")).and_then(|d| d.some(c)).cloned() }
fn sum_at(d: &[f64], pick: &dyn Fn(usize) -> bool) -> J { let v: Vec<f64> = (0..d.len()).filter(|i| pick(*i)).map(|i| d[i]).collect(); obj! {"n" => v.len() as i64, "sum_d" => np::sum(&v)} }
fn engine(x: &Side) -> Res<J> {
    let out: Vec<(&Trip, &Exit)> = x.trips.iter().filter_map(|t| Some((t, t.out.as_ref()?))).collect();
    let share = |n: usize, of: usize| (of > 0).then(|| n as f64 / of as f64);
    let flips = x.trips.iter().filter(|t| out.iter().any(|(u, o)| u.pos.coin == t.pos.coin && o.why == "signal" && o.ms == t.pos.entry_ms && u.pos.dir != t.pos.dir)).count();
    let mut llm = obj! {};
    for j in &x.js { if let Some(m) = j.some("llm").and_then(J::s) { let n = llm.int(m).unwrap_or(0); llm.set(m, n + 1) } }
    let fail = COINS.iter().map(|c| (c.to_string(), J::from(share(x.js.iter().filter(|j| j.get("decisions").and_then(|d| d.get(c)) == Some(&J::Null)).count(), x.js.len())))).collect();
    let mut tries: BTreeMap<&str, i64> = BTreeMap::new();
    for t in &x.tries { *tries.entry(t.str("cycle")?).or_default() += 1 }
    Ok(obj! {"trades" => x.trips.len() as i64, "closed" => out.len() as i64, "signal_exit_ratio" => share(out.iter().filter(|o| o.1.why == "signal").count(), out.len()), "mean_hold_h" => np::mean(&out.iter().map(|(t, o)| (o.ms - t.pos.entry_ms) as f64 / 3_600_000.0).collect::<Vec<_>>()),
        "cost_usd" => out.iter().map(|o| o.1.cost).sum::<f64>(), "flips" => flips as i64, "models" => llm, "timeouts" => x.js.iter().flat_map(|j| j.get("failures").map(J::obj).unwrap_or_default()).filter(|f| f.1 == J::from("timeout")).count() as i64,
        "coin_fail_rate" => J::Obj(fail), "retried_cycles" => J::Obj(tries.into_iter().filter(|t| t.1 > 1).map(|(c, n)| (c.to_string(), J::from(n))).collect())})
}
/// Cycles where the prompt made again from the saved snapshot has another hash than the one written.
pub fn prompt_mismatch(js: &[J], snaps: &[J]) -> Res<Vec<String>> {
    let sn = by_cycle(snaps)?;
    let mut bad = vec![];
    for j in js {
        let (Some(h), Some(s)) = (j.some("prompt_sha256"), sn.get(&at(j)?)) else { continue };
        if *h != J::from(sha256(judge::prompt(s.get("snapshot").ok_or("shape of the snapshot")?, j.some("positions_shown"))?.as_bytes())) { bad.push(j.str("cycle")?.into()) }
    }
    Ok(bad)
}
fn reports(d: &[f64], cycles: &[i64], x: &Side, y: &Side, m: &Market, seed: u32) -> Res<J> {
    let (jx, jy) = (by_cycle(&x.js)?, by_cycle(&y.js)?);
    let row = |j: &BTreeMap<i64, &J>, t: i64| j.get(&t).copied().filter(|j| judged(j)).cloned();
    let same: Vec<bool> = cycles[..d.len()].iter().map(|t| matches!((row(&jx, *t), row(&jy, *t)), (Some(a), Some(b)) if a.get("llm") == b.get("llm"))).collect();
    let mut models = obj! {};      // split by model
    for m in cycles[..d.len()].iter().zip(&same).filter(|x| *x.1).filter_map(|(t, _)| row(&jx, *t)?.some("llm")?.s().map(String::from)).collect::<BTreeSet<_>>() { models.set(&m, sum_at(d, &|i| same[i] && row(&jx, cycles[i]).is_some_and(|j| j.get("llm") == Some(&J::from(m.as_str()))))) }
    let held = |s: &Side, t: i64| -> BTreeSet<(String, i64)> { s.trips.iter().filter(|x| x.pos.entry_ms < t && x.out.as_ref().is_none_or(|o| o.ms > t)).map(|x| (x.pos.coin.clone(), x.pos.dir)).collect() };
    let same_hold = cycles.iter().filter(|t| held(x, **t) == held(y, **t)).count() as f64 / cycles.len() as f64;
    // Cycles in which this ledger holds on and M61 flipped
    let kept_flipped = |i: usize| y.trips.iter().any(|t| (cycles[i]..cycles[i + 1]).contains(&t.pos.entry_ms) && y.trips.iter().any(|u| u.pos.coin == t.pos.coin && u.pos.dir != t.pos.dir && u.out.as_ref().is_some_and(|o| o.why == "signal" && o.ms == t.pos.entry_ms))
        && x.trips.iter().any(|v| v.pos.coin == t.pos.coin && v.pos.entry_ms < cycles[i] && v.out.as_ref().is_none_or(|o| o.ms > t.pos.entry_ms)));
    let reentry = x.trips.iter().map(|t| x.trips.iter().filter(|u| u.pos.coin == t.pos.coin && u.pos.dir == t.pos.dir && u.out.as_ref().is_some_and(|o| o.why != "signal" && (1..=15 * M).contains(&(t.pos.entry_ms - o.ms)))).count() as i64).sum::<i64>();
    let lag = |s: &Side| np::median(&cycles.iter().flat_map(|c| s.trips.iter().map(move |t| t.pos.entry_ms - c)).filter(|x| (0..STEP).contains(x)).map(|x| x as f64).collect::<Vec<_>>()).map(|x| x / M as f64);
    let titles = |s: &J| -> BTreeSet<String> { s.get("snapshot").and_then(|s| s.get("news")).map(J::arr).unwrap_or_default().iter().map(|n| n.get("title").and_then(J::s).unwrap_or("").into()).collect() };
    let sy = by_cycle(&y.snaps)?;
    let mut overlap = vec![];
    for s in &x.snaps { if let Some(o) = sy.get(&at(s)?) { let (a, b) = (titles(s), titles(o)); overlap.push(a.intersection(&b).count() as f64 / a.union(&b).count().max(1) as f64) } }
    let (mut level, mut agree) = (vec![], BTreeMap::<&str, Vec<f64>>::new());
    for (i, t) in cycles.iter().enumerate() {
        for c in COINS {
            if let (Some(a), Some(b)) = (some(jx.get(t).copied(), c), some(jy.get(t).copied(), c)) { agree.entry(c).or_default().push((a.str("direction")? == b.str("direction")?) as i64 as f64) }
            let (Some(a), Some(b), true) = (some(row(&jx, *t).as_ref(), c), some(row(&jy, *t).as_ref(), c), i < d.len()) else { continue };
            let px = |t: i64| m.open(c, t).ok_or_else(|| format!("{c} {} no 1-minute bars", iso_ms(t)));
            level.push((sign(&a)? - sign(&b)?) * (px(t + STEP)? / px(*t)? - 1.0));
        }
    }
    let seq = replay::seq(&x.js)?;
    let fixed = cycle_ms(FIXED)?;
    Ok(obj! {"lb95_3d" => np::percentile(&boot(d, 3, seed), 5.0), "lb95_14d" => np::percentile(&boot(d, 14, seed), 5.0), "same_model" => sum_at(d, &|i| same[i]), "by_model" => models,
        "without_faulty_recorder" => sum_at(d, &|i| cycles[i] >= fixed), "kept_while_m61_flipped" => sum_at(d, &kept_flipped), "variant" => engine(x)?, "m61" => engine(y)?, "same_holding_ratio" => same_hold, "reentry_after_exit" => reentry,
        "entry_lag_min_median" => vec![lag(x), lag(y)], "news_overlap_median" => np::median(&overlap), "pre_settle_failed" => x.js.iter().map(|j| j.get("pre_settle_failed").map_or(0, |v| v.arr().len() as i64)).sum::<i64>(),
        "prompt_mismatch" => obj! {"variant" => prompt_mismatch(&x.js, &x.snaps)?, "m61" => prompt_mismatch(&y.js, &y.snaps)?}, "funding_recheck" => obj! {"variant" => funding_check(&x.ev, m)?, "m61" => funding_check(&y.ev, m)?},
        "decision_level" => obj! {"n" => level.len() as i64, "mean_diff" => np::mean(&level)}, "direction_agreement" => J::Obj(agree.iter().map(|(c, v)| (c.to_string(), np::mean(v).into())).collect()),
        "shift_p" => super::shift(seq.len(), 6, &|k| replay::coins(&seq, k, m, None))?.p})
}
/// What the SNS input looked like (reported, M66 §3).
fn posts(d: &[f64], cycles: &[i64], snaps: &[J]) -> Res<J> {
    let sn = by_cycle(snaps)?;
    let share = |f: &dyn Fn(&J) -> bool| (!snaps.is_empty()).then(|| snaps.iter().filter(|s| f(s)).count() as f64 / snaps.len() as f64);
    let count = |k: &str| snaps.iter().filter_map(|s| meta(s)?.int(k).ok()).sum::<i64>();
    let per = COINS.iter().map(|c| (c.to_string(), J::from(np::median(&snaps.iter().filter_map(|s| s.get("snapshot")?.get("bluesky")?.some(c)?.num("posts_in_page").ok()).collect::<Vec<_>>())))).collect();      // a coin whose searches all failed (null) is unknown, not 0
    Ok(obj! {"delivered_only" => sum_at(d, &|i| sn.get(&cycles[i]).is_some_and(|s| delivered(s))), "delivered_ratio" => share(&delivered), "posts_per_coin_median" => J::Obj(per),
        "saturated_ratio" => share(&|s| meta(s).and_then(|m| m.get("queries")).is_some_and(|q| q.obj().iter().any(|q| q.1.get("saturated") == Some(&true.into())))),
        "dropped_dup" => count("dropped_dup"), "dropped_author_cap" => count("dropped_author_cap"), "skipped_bad_post" => count("skipped_bad_post")})
}
