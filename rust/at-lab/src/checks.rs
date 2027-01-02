//! The checks of the promotion verdict, one entry each (`CHECKS`), and which of them decide (`config/judge.yaml`).
//! **Take one out or put one in**: its line in `config/judge.yaml`. What has no line is still measured and shown, for reading.
//! **A new kind of check**: one entry in `CHECKS`, its words in `webapp/src/components/Verdicts.tsx` (a test asks for them), and a line in `config/judge.yaml`. `at-lab calibrate` then tells how often every set of checks is wrong.
use crate::candidates::{Candidate, Set};
use crate::data::Sym;
use crate::judge::{corr, date, looks_ahead, placebo, time_axes, Axis, Op, MIN_TRADES, SEED, SLIP};
use crate::overfit::{edge, Edge};
use crate::sim::{pool, simulate, stats, Run, Signals, INIT};
use crate::Res;
use at_runtime::replay::iso_naive;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const DAY: f64 = 86400.0;
const MIN_BARS: usize = 260;
const PLACEBOS: usize = 1000;
/// Days of "the last year".
pub const YEAR: usize = 365;

/// What is judged. venues = (exchange, Calmar over the same period — None if it could not be measured), the first is where it would run. limit = highest correlation allowed with the operating engines. tried = things tried for this idea so far (trials.rs).
pub struct Given<'a> { pub c: &'a Candidate, pub set: &'a Set, pub tf: &'a str, pub syms: &'a [(String, Sym)], pub fee: f64, pub venues: &'a [(String, Option<f64>)], pub ops: &'a [Op], pub limit: f64, pub tried: usize, pub workers: usize }
/// A limit in percent as it was typed in: 99.9, not 100, and 57, not 56.99999999999999.
pub fn typed(x: f64) -> f64 { (x * 1e8).round() / 1e6 }
/// What a check says: value, condition to pass, passed (None = unknown, no pass).
type Said = (String, String, Option<bool>);
/// Base = decides in every set of checks, the verdict is worth nothing without it. Free = decides where `config/judge.yaml` names it.
#[derive(Clone, Copy, PartialEq)]
enum Kind { Base, Free }
/// limit = (usual, lowest, highest) when the file may set one; `ask` gets it. small = said even when there are too few trades to measure the rest.
pub struct Check { pub name: &'static str, pub from: &'static str, kind: Kind, limit: Option<(f64, f64, f64)>, small: bool, ask: fn(&Case, f64) -> Said }

const fn base(name: &'static str, from: &'static str, ask: fn(&Case, f64) -> Said) -> Check { Check { name, from, kind: Kind::Base, limit: None, small: false, ask } }
const fn free(name: &'static str, from: &'static str, ask: fn(&Case, f64) -> Said) -> Check { Check { kind: Kind::Free, ..base(name, from, ask) } }
const fn with(c: Check, usual: f64, low: f64, high: f64) -> Check { Check { limit: Some((usual, low, high)), ..c } }
const fn always(c: Check) -> Check { Check { small: true, ..c } }

/// The last check is not asked here but in `judge::run`: it opens the closed year, once, when everything else has passed. 0 = only the sum counts.
pub const CLOSED: Check = with(base("the closed last year", "the user, 2026-12-31 and 2027-01-02", |_, _| ("not opened".into(), String::new(), None)), 0.7, 0.0, 0.999);
pub static CHECKS: &[Check] = &[
    always(base("sample", "tool", |x, _| (format!("trades {} · bars {}", x.n, x.bars), format!("trades ≥ {MIN_TRADES}, bars ≥ {MIN_BARS}"), Some(x.enough)))),
    base("repeatable", "tool", |x, _| ("twice with the same input".into(), "difference of the final capital < 0.000001".into(), Some(ends(&x.runs).iter().zip(ends(&x.again)).all(|(a, b)| (a - b).abs() < 1e-6)))),
    base("no ruin", "added", |x, _| {
        let broke = x.runs.iter().chain(&x.hard).zip(x.g.syms.iter().chain(x.g.syms)).filter(|(r, _)| r.realized.last().is_some_and(|x| x.1 <= 0.0)).map(|x| x.1.0.as_str()).collect::<BTreeSet<_>>();
        (if broke.is_empty() { "none".into() } else { broke.iter().copied().collect::<Vec<_>>().join(" ") }, "the capital of no symbol reaches 0".into(), Some(broke.is_empty()))
    }),
    free("slippage (0.4% round trip)", "tool", |x, _| x.dear(&x.more)),
    free("slippage (0.3% per side)", "skill", |x, _| x.dear(&x.hard)),
    free("entering one bar late", "matrix", |x, _| { let late = stats(&pool(&x.late)).apr; (format!("{} a year", pct(late)), "yearly return > 0".into(), Some(late > 0.0)) }),
    free("last two years (from the last exit)", "tool", |x, _| x.two_years(x.all.trades.last().map_or(0.0, |x| x.exit_t))),
    free("last two years (from the end of the data)", "skill", |x, _| x.two_years(x.g.syms.iter().map(|x| x.1.span().1).fold(f64::MIN, f64::max))),
    free("concentration (10%, at most 10 trades)", "tool", |x, _| x.without((0.1 * x.n as f64).round_ties_even().clamp(1.0, 10.0) as usize)),
    free("concentration (20 trades)", "skill", |x, _| x.without(20)),
    free("survivorship", "tool", |x, _| {
        let lost: Vec<f64> = x.all.trades.iter().map(|x| x.ret).filter(|x| *x < 0.0).collect();
        let r = if lost.is_empty() { 0.02 } else { -lost.iter().sum::<f64>() / lost.len() as f64 };
        let all = total(&x.runs);
        let left = all - 100.0 * r * ((0.05 * x.n as f64) as usize).max(1) as f64;
        (if all > 0.0 { format!("{} ({:.0}% more of the trades would have to be delisted to break even)", pct(left), all / x.n as f64 / r) } else { format!("{} (a loss already)", pct(left)) }, "sum > 0 even with an average loss added for 5% of the trades".into(), Some(left > 0.0))
    }),
    with(free("regime (years)", "tool", |x, need| {
        let mut year: BTreeMap<String, f64> = BTreeMap::new();
        for x in &x.all.trades { *year.entry(date(x.exit_t)[..4].into()).or_default() += x.ret }
        let won = year.values().filter(|x| **x > 0.0).count();
        (format!("winning years {won}/{}", year.len()), format!("years ≥ 3, winning years ≥ {}%", typed(need)), Some(year.len() >= 3 && won as f64 / year.len() as f64 >= need))
    }), 0.7, 0.0, 1.0),
    free("exchange consistency", "skill", |x, _| {
        let (v, rest) = (x.g.venues, x.g.venues.len().saturating_sub(1));
        let (yes, none) = (v.iter().skip(1).filter(|v| v.1.is_some_and(|x| x > 0.0)).count(), v.iter().skip(1).filter(|v| v.1.is_none()).count());
        let same = match v.first().and_then(|v| v.1) { _ if rest == 0 => None, None => None, Some(x) if !(x > 0.0) => Some(false), _ if yes * 2 > rest => Some(true), _ if (yes + none) * 2 <= rest => Some(false), _ => None };
        (v.iter().map(|(v, x)| format!("{v} {}", x.map_or("unknown".into(), |x| format!("{x:.2}")))).collect::<Vec<_>>().join(" · ") + if rest == 0 { " · no other exchange to compare with" } else { "" }, "Calmar over the same span: exchange to trade on > 0, most of the others > 0".into(), same)
    }),
    free("T1 share of the best year", "tool, skill", |x, _| x.time(0)),
    free("T2 yearly return without that year", "tool, skill", |x, _| x.time(1)),
    free("T3 losing years", "tool, skill", |x, _| x.time(2)),
    free("T4 worst month", "tool, skill", |x, _| x.time(3)),
    free("T5 losing months in a row", "tool, skill", |x, _| x.time(4)),
    free("T6 calendar years", "tool, skill", |x, _| x.time(5)),
    free("correlation with operation", "tool", |x, _| {
        let near: Vec<(f64, String, bool)> = x.g.ops.iter().map(|o| {
            let (r, m) = (corr(&x.all.realized, &o.real, o.end), o.mark.as_ref().map(|m| corr(&x.all.equity, m, o.end)));
            let say = |x: Option<f64>| x.map_or("unknown".into(), |x| format!("{x:+.2}"));
            (r.unwrap_or(0.0).abs().max(m.flatten().unwrap_or(0.0).abs()), format!("{} realised {} · valued {}", o.name, say(r), m.map_or("none (no daily bars)".into(), say)), r.is_some() && m != Some(None))      // the 0 of an unknown side is held back by the third field
        }).collect();
        let (top, limit) = (near.iter().max_by(|a, b| a.0.total_cmp(&b.0)), x.g.limit);
        let ok = match top { None => None, Some(x) if x.0 >= limit => Some(false), _ => near.iter().all(|x| x.2).then_some(true) };
        (top.map_or("no settled trades".into(), |x| format!("{:.2} ({}){}", x.0, x.1, near.iter().filter(|x| !x.2).map(|x| format!(" / unknown: {}", x.1)).collect::<String>())), format!("correlation of daily returns (absolute) < {limit}, realised and valued both"), ok)
    }),
    free("placebo", "registration", |x, _| (x.luck.map_or("unknown".into(), |p| format!("p {p:.5} ({} random shifts, seed {SEED})", x.times)), format!("p < {:.5} (0.05 ÷ {}: parameter sets {}, tried for this idea so far {})", x.bar, x.many, x.g.c.sets.len(), x.g.tried), x.luck.map(|p| p < x.bar))),
    with(free("better than luck", "the user, 2027-01-02", |x, need| {
        let (year, rule) = (365.0f64.sqrt(), format!("≥ {}% sure: deflated Sharpe ratio of what is left after the share of just holding", typed(need)));
        match x.edge.sure(x.many) { Err(why) => (why, rule, None), Ok((p, s, floor)) => (format!("{:.1}% sure (Sharpe {:.2} a year, the best of {} useless tries would show {:.2})", part(p), s * year, x.many, floor * year), rule, Some(p >= need)) }
    }), 0.99, 0.5, 0.9999),
    with(free("still alive", "the user, 2027-01-02", |x, need| {
        let p = x.edge.recent(YEAR);
        (p.map_or("unknown".into(), |p| format!("{:.1}% sure", part(p))), format!("≥ {}% sure that the last {YEAR} days seen here earned something beyond the share of just holding", typed(need)), p.map(|p| p >= need))
    }), 0.8, 0.5, 0.999),
    always(base("look-ahead", "tool", |x, _| (if x.ahead.is_empty() { "the same on every bar".into() } else { x.ahead.join(" · ") }, "signal with the bars up to there = signal with all bars".into(), Some(x.ahead.is_empty())))),
    always(base("fill assumptions", "added", |x, _| {
        let (r, stops) = (&x.g.set.rules, x.g.set.rules.stop > 0.0 || x.sigs.iter().any(|g| !g.line.is_empty()));
        let why: Vec<&str> = [(!r.open_first, "a bar that starts beyond the stop line is filled at the stop price (open_first off)"), (r.stop_slip <= 0.0, "the stop has no slippage (stop_slip 0)")].iter().filter(|x| stops && x.0).map(|x| x.1).collect();
        // A script with its own fills: trades closed inside a bar were filled exactly on the line (slippage 0)
        let why = if x.sigs.iter().map(|g| g.inside).sum::<usize>() > 0 { vec!["the script fills right on its line within the bar (slippage 0)"] } else { why };
        let why = if r.take > 0.0 && !r.open_first { [why, vec!["a take-profit reached later in the bar is paid although the exit was due at its open (open_first off)"]].concat() } else { why };
        (if !why.is_empty() { why.join(" · ") } else if !stops { "no stop".into() } else { format!("looks from the open · stop slippage {:.1}%", r.stop_slip * 100.0) }, "the stop is not filled too favourably".into(), Some(why.is_empty()))
    })),
];

fn pct(x: f64) -> String { format!("{x:+.1}%") }
/// A share as a percentage cut off, not rounded up to the limit it missed.
fn part(p: f64) -> f64 { (p * 1000.0).floor() / 10.0 }
fn sum(v: impl Iterator<Item = f64>) -> f64 { v.sum::<f64>() * 100.0 }
fn total(r: &[Run]) -> f64 { sum(r.iter().flat_map(|x| &x.trades).map(|t| t.ret)) }
fn ends(r: &[Run]) -> Vec<f64> { r.iter().map(|x| x.equity.last().map_or(INIT, |e| e.1)).collect() }

/// Everything measured once, for all checks: the runs at the usual cost, again the same, dearer, one bar late.
pub struct Case<'a> { g: &'a Given<'a>, sigs: Vec<Signals>, runs: Vec<Run>, again: Vec<Run>, more: Vec<Run>, hard: Vec<Run>, late: Vec<Run>, all: Run, n: usize, bars: usize, enough: bool, time: Vec<Axis>, edge: Edge, many: usize, bar: f64, times: usize, luck: Option<f64>, ahead: Vec<String> }
impl<'a> Case<'a> {
    pub fn new(g: &'a Given<'a>) -> Res<Case<'a>> {
        let Given { c, set, syms, fee, .. } = *g;
        let ask = || -> Vec<Signals> { syms.iter().map(|(_, s)| (c.signal)(&s.sig, &set.p)).collect() };
        let play = |sigs: &[Signals], slip: f64, late: usize| syms.iter().zip(sigs).map(|((b, s), g)| simulate(s, g, &set.rules, 2.0 * fee + slip, late, s.span().0).map_err(|e| format!("{b}: {e}"))).collect::<Res<Vec<Run>>>();
        let sigs = ask();
        let runs = play(&sigs, SLIP[0], 0)?;
        let all = pool(&runs);
        let (n, bars) = (all.trades.len(), syms.iter().map(|x| x.1.sig.t.len()).min().unwrap_or(0));
        let enough = n >= MIN_TRADES && bars >= MIN_BARS;
        let many = g.tried.max(c.sets.len());
        let bar = 0.05 / many as f64;
        let times = PLACEBOS.max((4.0 / bar) as usize);      // with 1000 shifts p never gets below 0.001
        let pnl: Vec<(f64, f64)> = runs.iter().flat_map(|r| r.realized.windows(2).map(|w| (w[1].0, (w[1].1 - w[0].1) / runs.len() as f64))).collect();
        Ok(Case { again: play(&ask(), SLIP[0], 0)?, more: play(&sigs, SLIP[1], 0)?, hard: play(&sigs, SLIP[2], 0)?, late: play(&sigs, SLIP[0], 1)?, time: time_axes(&pnl, INIT), edge: edge(c, set, g.tf, syms, 2.0 * fee + SLIP[0])?,
            luck: if enough { placebo(syms, &runs, 2.0 * fee + SLIP[0], times) } else { None },
            ahead: syms.iter().filter_map(|(b, s)| { let (n, k) = looks_ahead(c.signal, &s.sig, &set.p, g.workers); k.map(|k| format!("{b} {n} bars (first {})", iso_naive((s.sig.t[k] * 1e6) as i64))) }).collect(),
            g, sigs, runs, all, n, bars, enough, many, bar, times })
    }
    /// Every check, in the order of the list. With too small a sample most are not measured — the luck of a few trades is not written down as a pass.
    pub fn axes(&self, plan: &Plan) -> Vec<Axis> {
        CHECKS.iter().map(|c| {
            let (value, rule, ok) = (c.ask)(self, plan.limit(c));
            let said = self.enough || c.small;
            Axis { name: c.name, value: if said { value } else { "not measured, the sample is too small".into() }, rule, from: c.from, ok: ok.filter(|_| said), counts: plan.counts(c) }
        }).collect()
    }
    fn dear(&self, r: &[Run]) -> Said { let x = total(r); (format!("{} (normally {})", pct(x), pct(total(&self.runs))), "sum of trade returns > 0".into(), Some(x > 0.0)) }
    fn two_years(&self, at: f64) -> Said {
        let v: Vec<f64> = self.all.trades.iter().filter(|x| x.exit_t >= at - 730.0 * DAY).map(|x| x.ret).collect();
        let x = sum(v.iter().copied());
        (if v.is_empty() { "no trades".into() } else { format!("{} ({} trades, from {})", pct(x), v.len(), date(at - 730.0 * DAY)) }, "sum of returns > 0 (what is held at the end is valued and counted)".into(), (!v.is_empty()).then_some(x > 0.0))
    }
    fn without(&self, k: usize) -> Said {
        let mut best: Vec<f64> = self.all.trades.iter().map(|x| x.ret).collect();
        best.sort_by(|a, b| b.total_cmp(a));
        let x = sum(best.iter().skip(k).copied());
        (if self.n > k { format!("{} (without the best {k}, all {})", pct(x), pct(total(&self.runs))) } else { "no trades left without them".into() }, "sum of the other returns > 0".into(), (self.n > k).then_some(x > 0.0))
    }
    fn time(&self, i: usize) -> Said { let a = &self.time[i]; (a.value.clone(), a.rule.clone(), a.ok) }
}
pub fn axes(g: &Given, plan: &Plan) -> Res<Vec<Axis>> { Ok(Case::new(g)?.axes(plan)) }

/// One set of checks: the free ones that decide, and the limits it sets.
#[derive(Clone, Debug)]
pub struct Plan { pub name: String, on: BTreeMap<&'static str, Option<f64>> }
impl Plan {
    pub fn counts(&self, c: &Check) -> bool { c.kind == Kind::Base || self.on.contains_key(c.name) }
    /// NaN for a check without a limit: whatever it would be compared with fails.
    pub fn limit(&self, c: &Check) -> f64 { self.on.get(c.name).copied().flatten().or(c.limit.map(|l| l.0)).unwrap_or(f64::NAN) }
}
/// Every set of checks in `config/judge.yaml`; used = the one that decides what is registered.
#[derive(Debug)]
pub struct Plans { pub used: String, pub all: Vec<Plan> }
impl Plans {
    pub fn pick(&self, name: Option<&str>) -> Res<&Plan> {
        let name = name.unwrap_or(&self.used);
        self.all.iter().find(|p| p.name == name).ok_or_else(|| format!("config/judge.yaml has no set of checks {name} — {}", self.all.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")))
    }
}
/// A name nobody knows, a limit where there is none or out of its range is an error: a check that quietly does not decide would let everything through.
pub fn plans(root: &Path) -> Res<Plans> { let f = root.join("config/judge.yaml"); read(&at_runtime::yaml::read(&f)?).map_err(|e| format!("{}: {e}", f.display())) }
pub fn read(v: &serde_json::Value) -> Res<Plans> {
    let top = v.as_object().ok_or("not a table")?;
    if let Some(k) = top.keys().find(|k| !["use", "sets"].contains(&k.as_str())) { return Err(format!("unknown key {k}")) }
    let used = top.get("use").and_then(|x| x.as_str()).ok_or("use: the name of a set is missing")?;
    let all = top.get("sets").and_then(|x| x.as_object()).ok_or("sets: a table of sets is missing")?.iter().map(|(name, l)| -> Res<Plan> {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') { return Err(format!("the name {name} may have letters, digits, _ and - only")) }
        let on = l.as_object().ok_or_else(|| format!("{name}: no checks"))?.iter().filter_map(|(k, x)| -> Option<Res<(&'static str, Option<f64>)>> { (|| {
            let c = CHECKS.iter().chain([&CLOSED]).find(|c| c.name == k).ok_or_else(|| format!("{name}: no check is called {k} (at-lab checks lists them)"))?;
            if x == &true { return Ok(Some((c.name, None))) }
            if x == &false { return if c.kind == Kind::Free { Ok(None) } else { Err(format!("{name}: {k} always decides, it cannot be turned off")) } }
            let (_, low, high) = c.limit.ok_or_else(|| format!("{name}: {k} takes true or false, not {x}"))?;
            let y = x.as_f64().filter(|y| (low..=high).contains(y)).ok_or_else(|| format!("{name}: {k} takes true, false or a limit from {low} to {high}, not {x}"))?;
            Ok(Some((c.name, Some(y))))
        })().transpose() }).collect::<Res<BTreeMap<_, _>>>()?;
        if !on.keys().any(|k| *k != CLOSED.name) { return Err(format!("{name}: no check is on")) }
        Ok(Plan { name: name.clone(), on })
    }).collect::<Res<Vec<_>>>()?;
    let out = Plans { used: used.into(), all };
    out.pick(None)?;
    Ok(out)
}
/// For `at-lab checks`: every check, and in which set it decides with which limit.
pub fn table(p: &Plans) -> String {
    let mut out = format!("set in use: {} (config/judge.yaml)\n{:<44}{}\n", p.used, "check", p.all.iter().map(|p| format!("{:<20}", p.name)).collect::<String>());
    for c in CHECKS.iter().chain([&CLOSED]) { out += &format!("{:<44}{}\n", c.name, p.all.iter().map(|p| format!("{:<20}", if !p.counts(c) { "for reading".into() } else { let l = p.limit(c); format!("{}{}", if c.kind == Kind::Base { "always" } else { "decides" }, if l.is_nan() { String::new() } else { format!(" {l}") }) })).collect::<String>().trim_end()) }
    out
}
