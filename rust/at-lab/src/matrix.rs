//! Splitting into cells, and the table — the old backtest matrix. A cell = exchange × market × group of symbols × interval (× parameter set of the candidate).
use crate::candidates::{find, Candidate, Set};
use crate::data::{load, No, Sym};
use crate::{engine, sim, Res};
use at_engines::spec::iso_day;
use at_ops::settle::calc::curve_stats;
use at_ops::settle::trade;
use at_ops::text::{cell, csv};
use at_runtime::replay::iso_naive;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Round-trip costs. Candidates = COST_GRID of the original _common, operating strategies = twice the spread per side (the engine takes the fee by itself).
pub const COSTS: [f64; 3] = [0.0006, 0.0012, 0.0020];
/// What a candidate pays there: a country that taxes sales adds its tax.
pub fn costs(venue: &str, market: &str) -> [f64; 3] { COSTS.map(|c| c + at_data::venue::sale_tax(venue, market)) }
pub const SPREADS: [f64; 3] = [0.0, 0.0005, 0.001];
const DAY: f64 = 86400.0;
/// An engine sells a few seconds after the bar closed — the bar that has just started then is not one it held.
const DELAY: f64 = 60.0;

pub struct Ask {
    pub name: String, pub root: PathBuf, pub data: PathBuf, pub venues: Vec<String>, pub markets: Vec<String>, pub targets: Vec<String>, pub tfs: Vec<String>,
    /// Empty = all.
    pub sets: Vec<String>,
    pub start: Option<f64>, pub end: Option<f64>, pub common: bool, pub min_trades: usize, pub workers: usize, pub now: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State { NotFor, Missing, Ran, Failed }
impl State { pub fn word(self) -> &'static str { match self { State::NotFor => "not applicable", State::Missing => "no data", State::Ran => "ran", State::Failed => "failed" } } }

/// One trade. gain = share of the whole cell's capital, ret = return of that trade, mae = worst move against it while held (NaN when unknown).
#[derive(Clone, Debug)]
pub struct Done { pub symbol: String, pub side: i8, pub opened: f64, pub closed: f64, pub entry: f64, pub exit: f64, pub reason: String, pub ret: f64, pub gain: f64, pub mae: f64 }
/// Result for one cost. mdd = for candidates with open holdings valued, for operating strategies as the settlement defines it (realized). late = yearly return entered one bar late. An unknown value = NaN (written as an empty cell). shared = the same trades out of one capital (bundles of a candidate at the highest cost only).
#[derive(Clone, Debug)]
pub struct Score { pub cost: f64, pub trades: Vec<Done>, pub curve: Vec<(f64, f64)>, pub cagr: f64, pub mdd: f64, pub mdd_realized: f64, pub calmar: f64, pub sharpe: f64, pub sortino: f64, pub exposure: f64, pub late: f64, pub shared: Vec<(&'static str, sim::Stats, f64)> }
pub struct Row { pub at: [String; 4], pub set: String, pub state: State, pub why: String, pub pass: bool, pub span: (f64, f64), pub scores: Vec<Score>, pub hold: f64, pub print: Vec<String> }

enum Work { Lab(&'static Candidate, &'static Set, Vec<(String, Sym)>), Live(engine::Plan) }
struct Todo { row: Row, work: Option<Work> }

/// Work over several cores. Progress every 30 s (stderr). Work that died without an answer never gets here (the thread scope stops with it).
pub(crate) fn spread<T: Sync, R: Send>(what: &str, workers: usize, jobs: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let (t0, next, (tx, rx)) = (Instant::now(), AtomicUsize::new(0), mpsc::channel());
    let mut out: Vec<Option<R>> = jobs.iter().map(|_| None).collect();
    std::thread::scope(|s| {
        for _ in 0..workers.clamp(1, jobs.len().max(1)) {
            let (tx, next, f) = (tx.clone(), &next, &f);
            s.spawn(move || while let Some((i, j)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| Some((i, jobs.get(i)?))) { if tx.send((i, f(j))).is_err() { break } });
        }
        drop(tx);
        loop {
            match rx.recv_timeout(Duration::from_secs(30)) {
                Ok((i, r)) => out[i] = Some(r),
                Err(mpsc::RecvTimeoutError::Timeout) => { let n = out.iter().flatten().count(); eprintln!("[{what}] {:.1} min · {n}/{} ({}%)", t0.elapsed().as_secs_f64() / 60.0, jobs.len(), n * 100 / jobs.len()) }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    let n = out.len();
    let out: Vec<R> = out.into_iter().flatten().collect();
    assert_eq!(out.len(), n, "a job that ended without an answer");
    out
}

/// All cells. One without data or one that does not fit gets its line too, with the reason.
pub fn run(a: &Ask) -> Res<Vec<Row>> {
    let lab = find(&a.name);
    if lab.is_none() && !engine::known(&a.name) { return Err(format!("{}: neither a candidate nor an operating strategy (at-lab list){}", a.name, crate::plugins::refused(&a.name))) }
    let sets: Vec<Option<&'static Set>> = match lab { Some(c) => c.sets.iter().filter(|s| a.sets.is_empty() || a.sets.iter().any(|x| x == s.name)).map(Some).collect(), None => vec![None] };
    if let Some(x) = a.sets.iter().find(|x| !sets.iter().flatten().any(|s| s.name == **x)) { return Err(format!("{}: no parameter set {x}", a.name)) }
    let twice = |l: &[String]| (1..l.len()).any(|i| l[..i].contains(&l[i]));
    if [&a.venues, &a.markets, &a.targets, &a.tfs].into_iter().any(|l| twice(l)) || a.targets.iter().any(|t| twice(&t.split('+').map(String::from).collect::<Vec<_>>())) { return Err("the same exchange, market, symbol and interval is given twice — its trades would count twice".into()) }
    let mut cells: Vec<([String; 4], Option<&'static Set>)> = vec![];
    for v in &a.venues { for m in &a.markets { for t in &a.targets { for tf in &a.tfs {
        crate::data::secs(tf)?;
        if t.split('+').any(str::is_empty) { return Err(format!("empty symbol bundle: {t:?}")) }
        let at = || [v.clone(), m.clone(), t.clone(), tf.clone()];
        let fit: Vec<_> = sets.iter().filter(|s| s.is_none_or(|s| s.tf.is_empty() || s.tf == tf)).collect();
        if fit.is_empty() { cells.push((at(), None)) } else { cells.extend(fit.into_iter().map(|s| (at(), *s))) }
    } } } }
    if cells.is_empty() { return Err("no cells — at least one exchange, market, symbol and interval".into()) }

    // Data is read only once each
    let mut keys: Vec<[String; 5]> = cells.iter().filter(|c| c.1.is_some()).flat_map(|(at, s)| at[2].split('+').map(|b| [at[0].clone(), at[1].clone(), b.into(), at[3].clone(), s.map_or("", |s| s.rules.path).into()])).collect();
    keys.sort();
    keys.dedup();
    let syms: BTreeMap<&[String; 5], Result<Sym, No>> = keys.iter().zip(spread("reading the data", a.workers, &keys, |k| load(&a.data, (&k[0], &k[1], &k[2]), &k[3], &k[4], a.now))).collect();
    let cfg = if lab.is_none() { at_runtime::yaml::config(&a.root.join("config.yaml"))? } else { Value::Null };

    let mut todo: Vec<Todo> = cells.into_iter().map(|(at, set)| {
        let bases: Vec<&str> = at[2].split('+').collect();
        let work = if let Some(w) = lab.and_then(|c| c.not_for(&at[1], &at[3])) { Err(No::NotFor(w)) } else { match (lab, set) {
            (Some(_), None) => Err(No::NotFor("no parameter set fits this interval".into())),
            (Some(c), Some(s)) => bases.iter().map(|b| syms[&[at[0].clone(), at[1].clone(), b.to_string(), at[3].clone(), s.rules.path.into()]].clone().map(|y| (b.to_string(), y))).collect::<Result<Vec<_>, _>>().map(|l| {
                let span = l.iter().fold((f64::MIN, f64::MAX), |x, y| (x.0.max(y.1.span().0), x.1.min(y.1.span().1)));
                (span, l.iter().map(|y| y.1.print.clone()).collect(), Work::Lab(c, s, l))
            }),
            (None, _) => engine::plan(&cfg, &a.data, &a.name, (&at[0], &at[1], &bases, &at[3]), a.now).map(|p| (p.span, p.print.clone(), Work::Live(p))),
        } };
        let mut row = Row { at, set: set.map_or(String::new(), |s| s.name.into()), state: State::Ran, why: String::new(), pass: false, span: (0.0, 0.0), scores: vec![], hold: f64::NAN, print: vec![] };
        let work = match work {
            Ok((span, print, w)) => { (row.span, row.print) = (span, print); Some(w) }
            Err(no) => { (row.state, row.why) = match no { No::NotFor(w) => (State::NotFor, w), No::Missing(w) => (State::Missing, w), No::Bad(w) => (State::Failed, w) }; None }
        };
        Todo { row, work }
    }).collect();

    let live: Vec<(f64, f64)> = todo.iter().filter(|t| t.work.is_some()).map(|t| t.row.span).collect();
    let both = live.iter().fold((f64::MIN, f64::MAX), |x, y| (x.0.max(y.0), x.1.min(y.1)));
    for t in todo.iter_mut().filter(|t| t.work.is_some()) {
        let (x, y) = if a.common { both } else { t.row.span };
        t.row.span = (a.start.map_or(x, |s| s.max(x)), a.end.map_or(y, |e| e.min(y)));
        if t.row.span.0 >= t.row.span.1 { return Err(format!("the spans do not overlap ({} ≥ {}) — --no-common gives each cell its own span", day(t.row.span.0), day(t.row.span.1))) }
    }
    let done = spread("paper trading", a.workers, &todo, |t| t.work.as_ref().map(|w| one(a, w, &t.row)));
    Ok(todo.into_iter().zip(done).map(|(mut t, r)| {
        match r {
            Some(Ok((scores, hold, why))) => { t.row.pass = passes(&scores, a.min_trades, lab.is_some()); (t.row.scores, t.row.hold, t.row.why) = (scores, hold, why) }
            Some(Err(e)) => (t.row.state, t.row.why) = (State::Failed, e),
            None => {}
        }
        t.row
    }).collect())
}
/// One candidate cell: (a score per cost, simply holding, note).
pub fn lab(c: &Candidate, set: &Set, l: &[(String, Sym)], costs: [f64; 3], (start, end): (f64, f64)) -> Res<(Vec<Score>, f64, String)> {
    let cut: Vec<(&str, Sym)> = l.iter().map(|(b, s)| (b.as_str(), s.until(end))).collect();
    let sigs: Vec<sim::Signals> = cut.iter().map(|(_, s)| (c.signal)(&s.sig, &set.p)).collect();
    // before any number: a signal that saw later bars earns whatever it likes
    for ((b, s), g) in cut.iter().zip(&sigs).filter(|x| x.1.stop.is_empty()) {
        if let Some(k) = crate::judge::peeks(c.signal, &s.sig, &set.p, g) { return Err(format!("{b}: the signal of bar {} is another one without the bars after it — it looks ahead", iso_naive((s.sig.t[k] * 1e6) as i64))) }
    }
    let play = |cost: f64, late: usize| cut.iter().zip(&sigs).map(|((b, s), g)| sim::simulate(s, g, &set.rules, cost, late, start).map_err(|e| format!("{b}: {e}"))).collect::<Res<Vec<_>>>();
    let scores = costs.iter().map(|cost| {
        let runs = play(*cost, 0)?;
        let one = |r: sim::Run| (sim::stats(&r), r.exposure);
        let shared = if runs.len() < 2 || *cost != costs[2] { vec![] } else {
            let own: Vec<&Sym> = cut.iter().map(|x| &x.1).collect();
            [("a purse for each symbol", one(sim::pool(&runs))), ("one capital, equal shares", one(sim::shared(&runs, |_, _| 1.0 / runs.len() as f64))), ("one capital, equal swings", one(sim::shared(&runs, sim::calm(&own))))].map(|(k, (s, x))| (k, s, x)).into()
        };
        let (all, late) = (sim::pool(&runs), sim::stats(&sim::pool(&play(*cost, 1)?)));
        let s = sim::stats(&all);
        let mut trades: Vec<Done> = cut.iter().zip(&runs).flat_map(|((b, _), r)| r.trades.iter().map(|t| Done { symbol: b.to_string(), side: t.side, opened: t.entry_t, closed: t.exit_t, entry: t.entry, exit: t.exit, reason: t.reason.into(), ret: t.ret, gain: t.ret / runs.len() as f64, mae: t.mae })).collect();
        trades.sort_by(|x, y| x.closed.total_cmp(&y.closed));
        Ok(Score { cost: *cost, trades, curve: all.realized, cagr: s.apr, mdd: s.mdd_mtm, mdd_realized: s.mdd_realized, calmar: s.calmar, sharpe: s.sharpe, sortino: s.sortino, exposure: s.exposure, late: late.apr, shared })
    }).collect::<Res<Vec<_>>>()?;
    Ok((scores, hold(cut.iter().map(|x| &x.1), start, end), String::new()))
}

/// Passed = enough trades and a profit even at the highest cost. A candidate must also earn when it enters one bar late (this sifts out signals that saw the future).
pub fn passes(s: &[Score], min_trades: usize, late: bool) -> bool { s.last().is_some_and(|x| x.trades.len() >= min_trades.max(1) && x.cagr > 0.0 && (!late || x.late > 0.0)) }

fn day(t: f64) -> String { iso_day(t.div_euclid(DAY) as i64) }
fn years(a: f64, z: f64) -> f64 { (z - a) / DAY / 365.25 }

/// One cell: a score per cost, the yearly return (%) of simply holding over the same period, and a remark.
fn one(a: &Ask, w: &Work, row: &Row) -> Res<(Vec<Score>, f64, String)> {
    let (start, end) = row.span;
    match w {
        Work::Lab(c, set, l) => lab(c, set, l, costs(&row.at[0], &row.at[1]), (start, end)),
        Work::Live(p) => {
            // The bars are used only to measure moves against a trade and simple holding — the engine decides on its own data
            let paths = row.at[2].split('+').map(|b| {
                let at = |tf: &str| load(&a.data, (&row.at[0], &row.at[1], b), tf, "", a.now);
                match at("1h") { Err(No::Missing(_)) => at(&row.at[3]), r => r }.map(|s| (b.to_string(), s)).map_err(|e| format!("{e:?}"))      // without 1h bars, the bars of the cell
            }).collect::<Res<BTreeMap<_, _>>>()?;
            let mut left = 0;
            let scores = SPREADS.iter().map(|half| { let (rows, open) = engine::run(p, &a.data, *half, start, end)?; left = open; live_score(2.0 * half, &rows, p.cap, &paths, start, end) }).collect::<Res<Vec<_>>>()?;
            Ok((scores, hold(paths.values(), start, end), if left > 0 { format!("the P&L of {left} holdings left at the end is not in it") } else { String::new() }))
        }
    }
}

/// Trade rows of the ledger → a score. Equity curve and drawdown are computed the same way as in the settlement (calc::curve_stats).
pub fn live_score(cost: f64, rows: &[Value], cap: f64, paths: &BTreeMap<String, Sym>, start: f64, end: f64) -> Res<Score> {
    let mut trades = rows.iter().map(|r| {
        let (t, m) = (trade(r)?, &r["metadata"]);
        let num = |k: &str| m[k].as_f64().filter(|x| x.is_finite() && *x > 0.0).ok_or_else(|| format!("a trade has no {k}: {r}"));
        let word = |a: &str, b: &str| m[a].as_str().or(m[b].as_str()).map(String::from).ok_or_else(|| format!("a trade has no {a}: {r}"));
        let (entry, side) = (num("entry_price")?, match word("side", "direction")?.as_str() { "long" => 1, "short" => -1, x => return Err(format!("unknown direction {x}")) });
        let (opened, closed) = (t.opened as f64 / 1e6, t.closed as f64 / 1e6);
        let b = &paths.get(&t.symbol).ok_or_else(|| format!("{}: a trade of a symbol that is not in the cell", t.symbol))?.path;
        let held = b.t.partition_point(|x| x + b.tf <= opened)..b.t.partition_point(|x| *x < closed - DELAY);
        let mae = held.map(|i| side as f64 * (if side > 0 { b.l[i] } else { b.h[i] } / entry - 1.0)).fold(0.0, f64::min);      // the order inside a bar is unknown, so the bars of entry and exit count whole
        Ok(Done { symbol: t.symbol.clone(), side, opened, closed, entry, exit: num("exit_price")?, reason: word("reason", "exit_reason")?, ret: t.pnl / t.size, gain: t.pnl / cap, mae })
    }).collect::<Res<Vec<Done>>>()?;
    trades.sort_by(|a, b| a.closed.total_cmp(&b.closed).then(a.gain.total_cmp(&b.gain)));      // at the same time losses first (as in the settlement)
    let mut now = cap;
    let curve: Vec<(f64, f64)> = std::iter::once((start, cap)).chain(trades.iter().map(|t| { now += t.gain * cap; (t.closed, now) })).collect();
    let daily: Vec<(i64, f64)> = ((start / DAY) as i64..=(end / DAY) as i64).map(|d| (d, curve[curve.partition_point(|x| x.0 < (d + 1) as f64 * DAY).max(1) - 1].1)).collect();
    let s = curve_stats(&daily, 365.0, &curve.iter().map(|x| ((x.0 * 1e6) as i64, x.1)).collect::<Vec<_>>());
    let f = |k: &str| s[k].as_f64().unwrap_or(f64::NAN);                         // what cannot be computed (Calmar with a drawdown of 0 …) = unknown
    Ok(Score { cost, trades, curve, cagr: f("cagr_pct"), mdd: f("mdd_pct"), mdd_realized: f("mdd_pct"), calmar: f("calmar"), sharpe: f("sharpe"), sortino: f64::NAN, exposure: f64::NAN, late: f64::NAN, shared: vec![] })
}

/// Yearly return (%) of just holding the symbols with equal money over the same period.
fn hold<'a>(l: impl Iterator<Item = &'a Sym>, start: f64, end: f64) -> f64 {
    let x: Vec<f64> = l.map(|s| {
        let c: Vec<f64> = s.sig.t.iter().zip(&s.sig.c).filter(|x| *x.0 >= start && *x.0 < end).map(|x| *x.1).collect();
        if c.len() < 2 { f64::NAN } else { c[c.len() - 1] / c[0] }
    }).collect();
    ((x.iter().sum::<f64>() / x.len() as f64).powf(1.0 / years(start, end)) - 1.0) * 100.0
}

/// Return per period from closed trades (% of the capital at its start). n = 4 year, 7 month. Periods without a trade are left out.
pub fn by_period(curve: &[(f64, f64)], n: usize) -> BTreeMap<String, f64> {
    let mut last: BTreeMap<String, f64> = BTreeMap::new();
    for x in &curve[1..] { last.insert(day(x.0)[..n].into(), x.1); }
    let mut before = curve[0].1;
    last.into_iter().map(|(k, v)| { let r = (v / before - 1.0) * 100.0; before = v; (k, r) }).collect()
}
/// The q position from below (in proportion between two values).
fn quantile(mut v: Vec<f64>, q: f64) -> f64 {
    if v.is_empty() || v.iter().any(|x| x.is_nan()) { return f64::NAN }
    v.sort_by(f64::total_cmp);
    let p = q * (v.len() - 1) as f64;
    v[p as usize] + (v[p.ceil() as usize] - v[p as usize]) * p.fract()
}
fn n2(x: f64) -> String { if x.is_finite() { format!("{x:.2}") } else { String::new() } }

/// The cells of one line of cells.csv. For a cell that was not run, the score fields are empty.
fn columns(r: &Row) -> Vec<(String, String)> {
    let ran = r.state == State::Ran;
    let mut out: Vec<(String, String)> = ["venue", "market", "target", "tf"].iter().zip(&r.at).map(|(k, v)| (k.to_string(), v.clone())).collect();
    let mut put = |k: &str, v: String| out.push((k.into(), v));
    put("set", r.set.clone());
    put("status", r.state.word().into());
    put("why", r.why.clone());
    put("start", if ran { day(r.span.0) } else { String::new() });
    put("end", if ran { iso_naive((r.span.1 * 1e6) as i64) } else { String::new() });
    put("pass", if ran { r.pass.to_string() } else { String::new() });
    let Some(top) = r.scores.last() else { return out };
    for s in &r.scores {
        let (n, won) = (s.trades.len() as f64, s.trades.iter().map(|t| t.gain.max(0.0)).sum::<f64>());
        let lost = -s.trades.iter().map(|t| t.gain.min(0.0)).sum::<f64>();
        for (k, v) in [("trades", n), ("win_pct", 100.0 * s.trades.iter().filter(|t| t.ret > 0.0).count() as f64 / n), ("cagr_pct", s.cagr), ("mdd_pct", s.mdd), ("mdd_realized_pct", s.mdd_realized), ("calmar", s.calmar), ("sharpe", s.sharpe), ("sortino", s.sortino),
                       ("pf", won / lost), ("avg_pct", 100.0 * s.trades.iter().map(|t| t.ret).sum::<f64>() / n), ("exposure", s.exposure), ("late_cagr_pct", s.late)] { put(&format!("{k}@{:.2}", s.cost * 100.0), if k == "trades" { v.to_string() } else { n2(v) }) }
    }
    let mae: Vec<f64> = top.trades.iter().map(|t| t.mae * 100.0).collect();
    put("mae_worst_pct", n2(quantile(mae.clone(), 0.0)));
    put("mae_p90_pct", n2(quantile(mae, 0.1)));
    put("bh_cagr_pct", n2(r.hold));
    put("vs_bh_pct", n2(top.cagr - r.hold));
    let old = top.curve[top.curve.partition_point(|x| x.0 < r.span.1 - 730.0 * DAY).max(1) - 1].1;
    put("recent2y_pct", n2((top.curve[top.curve.len() - 1].1 / old - 1.0) * 100.0));
    let mut g: Vec<f64> = top.trades.iter().map(|t| t.gain * 100.0).collect();
    g.sort_by(|a, b| b.total_cmp(a));
    put("ex_top10_pct", n2(g.iter().skip((g.len() / 10).max(1)).sum()));
    let mut by: BTreeMap<&str, f64> = BTreeMap::new();
    for t in &top.trades { *by.entry(&t.symbol).or_default() += t.gain * 100.0 }
    let list = |m: Vec<(String, f64)>| m.iter().map(|(k, v)| format!("{k}:{v:.2}")).collect::<Vec<_>>().join(" ");
    put("by_symbol_pct", list(by.into_iter().map(|(k, v)| (k.into(), v)).collect()));
    put("year_pct", list(by_period(&top.curve, 4).into_iter().collect()));
    put("month_pct", list(by_period(&top.curve, 7).into_iter().collect()));
    out
}

pub fn cells_csv(rows: &[Row]) -> String {
    let all: Vec<Vec<(String, String)>> = rows.iter().map(columns).collect();
    let head: Vec<&String> = all.iter().max_by_key(|r| r.len()).map_or(vec![], |r| r.iter().map(|x| &x.0).collect());
    let line = |v: Vec<&str>| v.iter().map(|x| cell(x)).collect::<Vec<_>>().join(",") + "\n";
    let mut s = line(head.iter().map(|h| h.as_str()).collect());
    for r in &all { s += &line((0..head.len()).map(|i| r.get(i).map_or("", |x| x.1.as_str())).collect()) }
    s
}

pub fn trades_csv(rows: &[Row]) -> String {
    let mut s = "venue,market,target,tf,set,cost,symbol,side,opened,closed,entry,exit,reason,ret,mae\n".to_string();
    for r in rows { for c in &r.scores { for t in &c.trades {
        s += &format!("{},{},{},{},{},{},{},{},{},{},{},{}\n", r.at.join(","), r.set, c.cost, t.symbol, t.side, iso_naive((t.opened * 1e6).round() as i64), iso_naive((t.closed * 1e6).round() as i64), t.entry, t.exit, t.reason, t.ret, t.mae);
    } } }
    s
}

/// A measured cell in one line, as it is printed: at the highest cost, on all of the capital. None = not measured.
pub fn told(r: &Row) -> Option<String> {
    let s = r.scores.last().filter(|_| r.state == State::Ran)?;
    let pc = |x: f64| if x.is_finite() { format!("{x:+.1}%") } else { "unknown".into() };
    Some(format!("{} {} {}: {} trades · {} a year · deepest fall {} · just holding {} a year", if r.pass { "pass" } else { "fail" }, r.at.join("/"), r.set, s.trades.len(), pc(s.cagr), pc(s.mdd), pc(r.hold)))
}
pub fn counts(rows: &[Row]) -> String {
    let n = |s: State| rows.iter().filter(|r| r.state == s).count();
    format!("cells {} · ran {} · passed {} · not applicable {} · no data {} · failed {}", rows.len(), n(State::Ran), rows.iter().filter(|r| r.pass).count(), n(State::NotFor), n(State::Missing), n(State::Failed))
}

pub fn summary(a: &Ask, rows: &[Row]) -> String {
    let lab = find(&a.name);
    let top = (if lab.is_some() { COSTS[2] } else { 2.0 * SPREADS[2] }) * 100.0;
    let more: String = a.venues.iter().filter(|_| lab.is_some()).flat_map(|v| a.markets.iter().map(move |m| (v, m))).filter(|(v, m)| at_data::venue::sale_tax(v, m) > 0.0).map(|(v, m)| format!(" ({v} {:.2}%, with its tax on sales)", costs(v, m)[2] * 100.0)).collect();
    let mark = |r: &Row| if r.pass { "pass" } else { "fail" };
    let ran: Vec<&Row> = rows.iter().filter(|r| r.state == State::Ran).collect();
    let mut l = vec![format!("# Candidate test {} — {}", a.name, lab.map_or("replay of the operating engine", |c| c.what)), String::new(),
        format!("- {}", counts(rows)),
        format!("- Span: {}", match ran.first() { Some(r) if a.common => format!("{} ~ {} (where all cells overlap)", day(r.span.0), day(r.span.1)), Some(_) => "each cell all its own data".into(), None => "none".into() }),
        format!("- Pass = at least {} trades, and a yearly return > 0 at a round-trip cost of {top:.2}%{more}{}. Rejecting or adopting is up to a person.", a.min_trades, if lab.is_some() { " and also when entering one bar late" } else { "" }),
        format!("- Differs from live: {}", match lab {
            Some(_) => "all of the capital goes in at once and compounds (no allocated share, no limit on holdings at a time) · fill = bar open (no 3-second delay, no order book) · cost = fixed round-trip rate · stop and take-profit look at the high and low of the fill bar (not at 1-minute bars)",
            None => "order book = made up (half spread 0 · 0.05 · 0.1%, fees on top) · no lot size and no smallest order amount · capital = by the config's shares, split only among the engines in the cell. The order limit per symbol is as in live, so a cell whose capital outgrows it does not enter any more",
        }),
        format!("- Multiple testing: {} cells ran. One cell passing is no ground to adopt — look whether it holds across exchanges, symbols and spans.", ran.len()),
        "- The worst adverse move counts up to the high and low of the exit bar (the order within the bar is unknown) — it can come out deeper than the stop line.".into()];
    let mut low: BTreeMap<&str, f64> = BTreeMap::new();
    for r in &ran { if let Some(s) = r.scores.last() { low.entry(&r.at[0]).and_modify(|x| *x = x.min(s.cagr)).or_insert(s.cagr); } }
    if !low.is_empty() { l.push(format!("- Lowest yearly return by exchange (expect this one): {}", low.iter().map(|(k, v)| format!("{k} {v:+.1}%")).collect::<Vec<_>>().join(", "))) }
    l.extend([String::new(), format!("## Cells (round-trip cost {top:.2}%{more})"), String::new(), "| cell | state | trades | per year | one bar late | max drawdown | Sharpe | worst adverse move | just holding |".into(), "|---|---|---|---|---|---|---|---|---|".into()]);
    let name = |r: &Row| format!("{} {}/{}/{}{}{}", r.at[2], r.at[0], r.at[1], r.at[3], if r.set.is_empty() { "" } else { " " }, r.set);
    let pc = |x: f64| if x.is_finite() { format!("{x:+.1}%") } else { "unknown".into() };
    for r in rows {
        l.push(match r.scores.last() {
            Some(s) if r.state == State::Ran => format!("| {} | {}{} | {} | {} | {} | {} | {} | {} | {} |", name(r), mark(r), if r.why.is_empty() { String::new() } else { format!(" ({})", r.why) }, s.trades.len(), pc(s.cagr), pc(s.late), pc(s.mdd), if s.sharpe.is_finite() { format!("{:.2}", s.sharpe) } else { "unknown".into() },
                pc(quantile(s.trades.iter().map(|t| t.mae * 100.0).collect(), 0.0)), pc(r.hold)),
            _ => format!("| {} | {}: {} | | | | | | | |", name(r), r.state.word(), r.why.replace(['|', '\n'], " ")),
        })
    }
    let split: Vec<(&&Row, &Score)> = ran.iter().filter_map(|r| Some((r, r.scores.last().filter(|s| !s.shared.is_empty())?))).collect();
    if !split.is_empty() {
        l.extend([String::new(), format!("## One capital for all symbols of a bundle (round-trip cost {top:.2}%{more})"), String::new(), "For reading only: the verdict of a cell and `at-lab judge` use a purse for each symbol. Equal swings = shares by 1 ÷ the spread of the last 60 bar returns. Picking the best of the three lines is one more thing tried.".into(), String::new(),
            "| cell | money | per year | max drawdown | Sharpe | in use on average |".into(), "|---|---|---|---|---|---|".into()]);
        for (r, s) in split { for (k, x, used) in &s.shared { l.push(format!("| {} | {k} | {} | {} | {:.2} | {:.0}% |", name(r), pc(x.apr), pc(x.mdd_mtm), x.sharpe, used * 100.0)) } }
    }
    for (title, n, only) in [("## By year, % (closed trades, on the capital at the start of that year)", 4, false), ("## By month, % (cells that passed)", 7, true)] {
        let t: Vec<(String, &Row, BTreeMap<String, f64>)> = ran.iter().filter(|r| !only || r.pass).filter_map(|r| Some((name(r), *r, by_period(&r.scores.last()?.curve, n)))).collect();
        if t.is_empty() { continue }
        let keys: BTreeSet<&String> = t.iter().flat_map(|x| x.2.keys()).collect();
        let val = |m: &BTreeMap<String, f64>, k: &String| m.get(k).map_or("·".into(), |v| format!("{v:+.1}"));
        l.extend([String::new(), title.into(), String::new()]);
        if only {
            l.push(format!("| month | {} |", t.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join(" | ")));
            l.push(format!("|---|{}", "---|".repeat(t.len())));
            for k in keys { l.push(format!("| {k} | {} |", t.iter().map(|x| val(&x.2, k)).collect::<Vec<_>>().join(" | "))) }
            l.push(format!("| winning months | {} |", t.iter().map(|x| format!("{}/{}", x.2.values().filter(|v| **v > 0.0).count(), x.2.len())).collect::<Vec<_>>().join(" | ")));
            l.push(format!("| share of the best month | {} |", t.iter().map(|x| { let s: f64 = x.2.values().sum(); if s > 0.0 { format!("{:.0}%", 100.0 * x.2.values().fold(0.0, |m: f64, v| m.max(*v)) / s) } else { "—".into() } }).collect::<Vec<_>>().join(" | ")));
        } else {
            l.push(format!("| cell | {} | winning years | verdict |", keys.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(" | ")));
            l.push(format!("|---|{}---|---|", "---|".repeat(keys.len())));
            for (who, r, m) in &t { l.push(format!("| {who} | {} | {}/{} | {} |", keys.iter().map(|k| val(m, k)).collect::<Vec<_>>().join(" | "), m.values().filter(|v| **v > 0.0).count(), m.len(), mark(r))) }
        }
    }
    l.extend([String::new(), "## Data".into(), String::new(), format!("folder {}", a.data.display()), String::new()]);
    l.extend(rows.iter().flat_map(|r| &r.print).collect::<BTreeSet<_>>().into_iter().map(|p| format!("- {p}")));
    l.join("\n") + "\n"
}

/// Writes the two files and reads them back to check the number of lines.
pub fn save(out: &Path, a: &Ask, rows: &[Row]) -> Res<()> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let f = out.join("cells.csv");
    at_ops::replace(&f, &cells_csv(rows))?;
    at_ops::replace(&out.join("summary.md"), &summary(a, rows))?;
    let back = csv(&std::fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))?);
    if back.len() != rows.len() + 1 || back.iter().any(|r| r.len() != back[0].len()) { return Err(format!("{}: the written lines differ from the number of cells ({} against {})", f.display(), back.len(), rows.len() + 1)) }
    Ok(())
}
