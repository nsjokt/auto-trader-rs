//! Progress of each engine towards its verdict — the criteria are written first, the numbers looked at after: at 20 closed trades (10 for event strategies) after its isolation day (`since` in the spec), or at 6 months, whichever comes first,
//! it is 'proposed to stop' when net profit (two-market engines include their KRW rebalancing, 12-27 user decision 33) < 0 or the yearly return on its seed < the 3.5 % of a bank deposit (docs/2026-11-21-fable-review-2-judgement-and-capital.md §2).
//! A strategy registered with `Judge::Forward` has its own pre-registered rule (`forward` below). The wording is only an agenda — stopping, keeping and weights are the user's.
use at_engines::registry::Judge;
use at_runtime::replay::{iso_naive, parse_iso};
use rusqlite::{params, Connection};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub type Res<T> = Result<T, String>;
/// Rows that are in the ledger but are not trades: interest · its reference point · money adjustments.
pub const TRADES_ONLY: &str = "trade_type NOT IN ('floor', 'floor_anchor', 'adjustment')";
const MAX_DAYS: f64 = 183.0;
const DEPOSIT_PCT: f64 = 3.5;

const START: &str = "2026-12-09";
const DUE: &str = "2027-06-09";
const LAST: &str = "2027-12-09";
const DAYS: usize = 30;                // entry days
const CLOSES: usize = 50;
const STOP_SLIP: f64 = 0.005;          // paper does not subtract slippage on a stop
const DD: f64 = -0.20;
const ONE: f64 = -0.15;
const CORR: f64 = 0.50;
const SEED_J: f64 = 377.58;            // the yearly return of the first verdict is divided by the seed at registration. With today's seed a change of weights would overturn a past verdict
const PARITY: f64 = 0.05;
const CLIP: f64 = 0.25;
const HI: f64 = 0.0020;
const K_UP: f64 = 20.0;
const K_DUE: &str = "2028-06-09";
const UP_CORR: f64 = 0.35;

/// One running engine (name, seed and isolation day of the spec).
pub struct Engine { pub name: String, pub seed: f64, pub since: String }
#[derive(Clone)]
struct Trade { size: f64, pnl: f64, adj: f64, opened: String, closed: String }
#[derive(Debug, Default)]
pub struct FwdRow { pub entry_days: usize, pub unit_mean_pct: Option<f64>, pub adj: f64, pub corr: Option<f64>, pub parity_bad: Option<f64>, pub k: Option<f64> }
#[derive(Debug)]
pub struct Row { pub engine: String, pub n: usize, pub need: usize, pub days: f64, pub pnl: f64, pub moved: f64, pub ann_pct: f64, pub verdict: &'static str, pub forward: Option<FwdRow> }
const GOING: &str = "in progress";

impl Row {
    pub fn is_forward(&self) -> bool { self.forward.is_some() }
    pub fn going(&self) -> bool { self.verdict == GOING }
    pub fn line(&self) -> String {
        let mut s = format!("- {}: {}/{} trades · {:.0}/{MAX_DAYS} days · {:+.2} USD", self.engine, self.n, self.need, self.days, self.pnl);
        if self.moved != 0.0 { s += &format!(" (trades {:+.2} · rebalancing {:+.2})", self.pnl - self.moved, self.moved) }
        if let Some(a) = &self.forward {
            s += &format!(" · entry days {}/{DAYS} · corrected for stops {:+.2} USD", a.entry_days, a.adj);
            if let Some(m) = a.unit_mean_pct { s += &format!(" · mean of the groups {m:+.2}%") }
            s += &format!(" · first verdict {DUE}");
            if let Some(p) = a.parity_bad { s += &format!(" · parity does not match {:.1}%", p * 100.0) }
            if let Some(k) = a.k { s += &format!(" · K {k:.1}") }
        }
        if !self.going() { s += &format!(" · {:+.1}% a year on the seed", self.ann_pct) }
        s + " → " + self.verdict
    }
}

fn mean(v: &[f64]) -> f64 { v.iter().sum::<f64>() / v.len() as f64 }
/// Number of the week, starting on Monday.
fn week(ts: &str) -> Res<i64> { Ok((parse_iso(&ts[..ts.len().min(19)])?.div_euclid(86_400_000_000) + 3).div_euclid(7)) }

/// Sequential test (Waudby-Smith & Ramdas 2023; the error rate holds however often one looks): the lowest upper bound of the 95 % confidence sequence for x ∈ [0, 1].
fn upper(x: &[f64]) -> f64 {
    let la = (2.0f64 / 0.05).ln();
    let (mut lx, mut l, mut vp, mut sx, mut sq, mut mu, mut var, mut hi) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.25, 1.0f64);
    for (i, &xi) in x.iter().enumerate() {
        let t = (i + 1) as f64;
        let lam = (2.0 * la / (var * t * (1.0 + t).ln())).sqrt().min(0.5);
        vp += 4.0 * (xi - mu) * (xi - mu) * (-(1.0 - lam).ln() - lam) / 4.0;
        lx += lam * xi;
        l += lam;
        hi = hi.min(lx / l + (la + vp) / l);
        sx += xi;
        mu = (0.5 + sx) / (t + 1.0);
        sq += (xi - mu) * (xi - mu);
        var = (0.25 + sq) / (t + 1.0);
    }
    hi
}
/// Wealth of the bet against 'mean ≤ 0.5' (20 or more = rejected at 5 %).
fn wealth(x: &[f64]) -> f64 {
    let (mut k, mut s, mut s2) = (1.0, 0.5, 0.25);
    for (i, &xi) in x.iter().enumerate() {
        let n = (i + 1) as f64;
        let (mu, d) = (s / n, s / n - 0.5);
        let var = (s2 / n - mu * mu).max(1e-6);
        k *= 1.0 + (d / (var + d * d)).clamp(0.0, 1.0) * (xi - 0.5);
        s += xi;
        s2 += xi * xi;
    }
    k
}

/// Stage 3 (after passing the first verdict): sequential test on the entry-day groups gathered since the start day. Tails cut at ±25 %. → (text, wealth K)
pub fn stage3(units: &[f64], corr: Option<f64>, day: &str) -> (&'static str, f64) {
    let x: Vec<f64> = units.iter().map(|r| (r.clamp(-CLIP, CLIP) + CLIP) / (2.0 * CLIP)).collect();
    let (k, hi) = (wealth(&x), upper(&x) * 2.0 * CLIP - CLIP);
    let mut rest = units.to_vec();
    rest.sort_by(f64::total_cmp);
    rest.truncate(units.len().saturating_sub(units.len().div_ceil(20).max(3)));      // still a profit without the best 5 % of entry days (at least 3)?
    if hi < HI || (day >= K_DUE && k < 1.0) { return ("proposal: stop it", k) }
    if k >= K_UP && !rest.is_empty() && mean(&rest) > 0.0 && corr.is_some_and(|c| c < UP_CORR) { return ("proposal: make it larger", k) }
    ("keep", k)
}

/// Share of mismatches in the parity watch. No file or no count = None.
fn parity_bad(dir: &Path, eng: &str) -> Res<Option<f64>> {
    let p = dir.join(format!("{eng}.json"));
    let v: Value = match std::fs::read(&p) { Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", p.display()))?, Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None), Err(e) => return Err(format!("{}: {e}", p.display())) };
    if !v["counts"].is_object() { return Err(format!("{}: no counts", p.display())) }
    let n = |k: &str| v["counts"][k].as_f64().unwrap_or(0.0);      // a kind that never occurred is not written = 0
    let (bad, good) = (n("exit_differs") + n("paper_only") + n("replay_only"), n("match"));
    Ok((bad + good > 0.0).then(|| bad / (bad + good)))
}

struct Stats { units: Vec<f64>, total: f64, ann: f64, corr: Option<f64> }
/// Entry-day groups (in entry order), adjustment sum, yearly % of seed, weekly correlation with the `vs` engines. Closed by `upto` only.
fn stats(tr: &[Trade], s8: &[(String, f64)], upto: &str, seed: f64, days: f64) -> Res<Stats> {
    let (mut by_day, mut wk, mut sw): (BTreeMap<&str, Vec<f64>>, BTreeMap<i64, f64>, BTreeMap<i64, f64>) = Default::default();
    let mut total = 0.0;
    for t in tr.iter().filter(|t| t.closed.as_str() <= upto) {
        if t.size != 0.0 { by_day.entry(&t.opened[..10]).or_default().push(t.adj / t.size) }
        *wk.entry(week(&t.closed)?).or_default() += t.adj;
        total += t.adj;
    }
    for (c, p) in s8.iter().filter(|x| x.0.as_str() <= upto) { *sw.entry(week(c)?).or_default() += p }
    let weeks: BTreeSet<i64> = wk.keys().chain(sw.keys()).copied().collect();
    let at = |m: &BTreeMap<i64, f64>| weeks.iter().map(|w| m.get(w).copied().unwrap_or(0.0)).collect::<Vec<_>>();
    let (x, y) = (at(&wk), at(&sw));
    let varies = |v: &[f64]| v.iter().any(|a| *a != v[0]);
    let corr = (weeks.len() >= 3 && varies(&x) && varies(&y)).then(|| {
        let (mx, my) = (mean(&x), mean(&y));
        let s = |a: &[f64], ma: f64, b: &[f64], mb: f64| a.iter().zip(b).map(|(p, q)| (p - ma) * (q - mb)).sum::<f64>();
        s(&x, mx, &y, my) / (s(&x, mx, &x, mx) * s(&y, my, &y, my)).sqrt()
    });
    Ok(Stats { units: by_day.values().map(|v| mean(v)).collect(), total, ann: total / seed / days * 365.0 * 100.0, corr })
}

/// The strategy lives on a few days of sharp rises, so entry-day groups are judged, not single trades.
/// shortcut: 'missing funding' and 'lasting engine errors' of stage 1 are not checked by itself (the parity watch alerts on them), add them once there are records to judge. Drawdown is of realized profit only.
fn forward(con: &Connection, e: &Engine, vs: &str, now: f64, parity: &Path) -> Res<Row> {
    let err = |x: rusqlite::Error| format!("ledger read: {x}");
    let upto = iso_naive((now * 1e6) as i64);
    let (day, t0) = (&upto[..10], parse_iso(&format!("{START}T00:00:00"))? as f64 / 1e6);
    let stopped = |m: Option<String>| { let m = m.unwrap_or_default().replace(['"', '\'', ' '], ""); m.contains("{reason:stop_loss") || m.contains(",reason:stop_loss") };      // metadata in the ledger is text in Python notation (not JSON)
    let tr: Vec<Trade> = con.prepare("SELECT size_usd, pnl_usd, opened_at, closed_at, metadata FROM trades WHERE engine = ? AND opened_at >= ? AND closed_at <= ? ORDER BY closed_at").map_err(err)?
        .query_map(params![e.name, START, upto], |r| {
            let (size, pnl): (f64, f64) = (r.get(0)?, r.get(1)?);
            Ok(Trade { size, pnl, adj: pnl - if stopped(r.get(4)?) { STOP_SLIP * size } else { 0.0 }, opened: r.get(2)?, closed: r.get(3)? })
        }).map_err(err)?.collect::<Result<_, _>>().map_err(err)?;
    let s8: Vec<(String, f64)> = con.prepare("SELECT closed_at, pnl_usd FROM trades WHERE engine LIKE ? AND closed_at >= ? AND closed_at <= ?").map_err(err)?
        .query_map(params![format!("{vs}%"), START, upto], |r| Ok((r.get(0)?, r.get(1)?))).map_err(err)?.collect::<Result<_, _>>().map_err(err)?;
    let days = ((now - t0) / 86400.0).max(1e-9);
    let (mut cum, mut peak, mut dd, mut worst, mut seen, mut judged): (f64, f64, f64, f64, BTreeSet<&str>, Option<String>) = (0.0, 0.0, 0.0, 0.0, BTreeSet::new(), None);
    for (i, t) in tr.iter().enumerate() {
        if t.size != 0.0 { seen.insert(&t.opened[..10]); worst = worst.min(t.pnl / t.size) }
        cum += t.adj;
        peak = peak.max(cum);
        dd = dd.min(cum - peak);
        if judged.is_none() && seen.len() >= DAYS && i + 1 >= CLOSES { judged = Some((&t.closed[..10]).max(DUE).to_string()) }      // day of the first verdict = the first day after 6 months with enough samples
    }
    let st = stats(&tr, &s8, &upto, e.seed, days)?;
    let par = parity_bad(parity, &e.name);
    let mut k = None;
    let verdict = if dd / e.seed <= DD || worst <= ONE { "proposal: stop it (standing limit)" }
        else if matches!(par, Ok(Some(p)) if p > PARITY) { "proposal: pause it (parity does not match)" }      // no rejection of the strategy, only until it is repaired
        else if let Err(e) = &par { eprintln!("{e}"); "verdict on hold (could not read the parity record)" }
        else if let Some(j) = judged.filter(|j| j.as_str() < day && j.as_str() <= LAST) {
            // Once, after the day of the verdict has ended and with data up to that day (measured again every week, the yearly return would sink in every week without a profit). After passing, stage 3 only
            let first = stats(&tr, &s8, &format!("{j}T23:59:59.999999"), SEED_J, (parse_iso(&format!("{j}T00:00:00"))? as f64 / 1e6 - t0) / 86400.0)?;
            if mean(&first.units) <= 0.0 || first.ann < DEPOSIT_PCT || first.corr.is_some_and(|c| c >= CORR) { "proposal: stop it" }
            else { let (v, w) = stage3(&st.units, st.corr, day); k = Some(w); v }
        }
        else if day >= LAST { "no verdict possible" }      // too few trades even after 12 months → whether to extend is the user's decision
        else { GOING };
    Ok(Row { engine: e.name.clone(), n: tr.len(), need: CLOSES, days, pnl: tr.iter().map(|t| t.pnl).sum::<f64>() + 0.0, moved: 0.0, ann_pct: st.ann, verdict,
             forward: Some(FwdRow { entry_days: st.units.len(), unit_mean_pct: (!st.units.is_empty()).then(|| mean(&st.units) * 100.0), adj: st.total, corr: st.corr, parity_bad: par.unwrap_or(None), k }) })
}

/// One row per running engine (by name). An engine without a closed trade since its isolation is left out — a forward-judged engine is always listed (it has a deadline).
pub fn progress(con: &Connection, engines: &[Engine], now: f64, parity: &Path) -> Res<Vec<Row>> {
    let mut out = vec![];
    for e in engines {
        let st = at_engines::registry::of_engine(&e.name);
        if let Some(Judge::Forward { vs }) = st.map(|s| s.judge) { out.push(forward(con, e, vs, now, parity)?); continue }
        let (n, pnl): (usize, f64) = con.query_row(&format!("SELECT COUNT(*), COALESCE(SUM(pnl_usd), 0.0) FROM trades WHERE engine = ? AND closed_at >= ? AND {TRADES_ONLY}"), params![e.name, e.since], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|x| format!("ledger read: {x}"))?;
        if n == 0 { continue }
        // The KRW rebalancing of a two-market engine is profit and loss that comes from running it → counted, as in the settlement (12-27 user decision 33). In the ledger it is a money adjustment named '<strategy>_rebalance'
        let id = st.map_or(e.name.as_str(), |s| s.decl.id);
        let moved: f64 = con.query_row("SELECT COALESCE(SUM(pnl_usd), 0.0) FROM trades WHERE engine = ? AND closed_at >= ?", params![format!("{id}_rebalance"), e.since], |r| r.get(0)).map_err(|x| format!("ledger read: {x}"))?;
        let pnl = pnl + moved;
        let days = (now - parse_iso(&e.since)? as f64 / 1e6).max(1e-4) / 86400.0;
        let need = match st.map(|s| s.judge) { Some(Judge::Closes(n)) => n, _ => 20 };      // rare-trade engines are judged after 10
        let ann = pnl / e.seed / days * 365.0 * 100.0;
        let verdict = if n < need && days < MAX_DAYS { GOING } else if pnl < 0.0 || ann < DEPOSIT_PCT { "proposal: stop it" } else { "keep" };
        out.push(Row { engine: e.name.clone(), n, need, days, pnl, moved, ann_pct: ann, verdict, forward: None });
    }
    out.sort_by(|a, b| a.engine.cmp(&b.engine));
    Ok(out)
}
