//! Numbers about luck. Two of them are checks of the verdict (checks.rs: "better than luck", "still alive"), the others stand next to it for reading.
//! Deflated Sharpe (Bailey, López de Prado 2014): how sure the profit per risk is above what the best of that many useless tries would show.
//! Overfitting probability (Bailey, Borwein, López de Prado, Zhu 2015): how often the parameter set that was best on one half of the time is in the lower half of all sets on the other.
use crate::candidates::{Candidate, Set};
use crate::data::{Bars, Sym};
use crate::sim::{pool, simulate, simulate_through, Signals};
use crate::Res;
use at_engines::spec::iso_day;
use std::collections::BTreeMap;

const DAY: f64 = 86400.0;
const EULER: f64 = 0.577_215_664_901_532_9;
/// The time is cut into this many pieces; every half of them is once the half that picks.
const PIECES: usize = 16;
/// Fewer days than this say nothing.
const MIN_DAYS: usize = 250;

pub struct Note { pub name: &'static str, pub value: String, pub rule: &'static str }

/// Normal distribution: share below x (Abramowitz, Stegun 7.1.26, off by at most 0.0000002).
pub fn below(x: f64) -> f64 {
    let (z, t) = (x.abs() / std::f64::consts::SQRT_2, 1.0 / (1.0 + 0.327_591_1 * x.abs() / std::f64::consts::SQRT_2));
    let tail = t * (0.254_829_592 + t * (-0.284_496_736 + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429)))) * (-z * z).exp() / 2.0;
    if x < 0.0 { tail } else { 1.0 - tail }
}
fn quantile(p: f64) -> f64 { let (mut a, mut z) = (-9.0, 9.0); for _ in 0..60 { let m = (a + z) / 2.0; if below(m) < p { a = m } else { z = m } } (a + z) / 2.0 }

/// The Sharpe the best of n useless tries is expected to show, when the tries spread by var.
pub fn best_of(n: usize, var: f64) -> f64 {
    if n < 2 { return 0.0 }
    let n = n as f64;
    var.sqrt() * ((1.0 - EULER) * quantile(1.0 - 1.0 / n) + EULER * quantile(1.0 - 1.0 / (n * std::f64::consts::E)))
}
/// How sure a Sharpe measured on t returns with this skew and kurtosis (normal = 3) is above `floor`. Both Sharpes per return, not per year.
pub fn sure(sharpe: f64, floor: f64, t: usize, skew: f64, kurt: f64) -> Option<f64> {
    let d = 1.0 - skew * sharpe + (kurt - 1.0) / 4.0 * sharpe * sharpe;
    (t > 1 && d > 0.0).then(|| below((sharpe - floor) * ((t - 1) as f64).sqrt() / d.sqrt())).filter(|x| x.is_finite())
}
/// Returns without the part that comes from holding the market (its weight = the slope of the one on the other).
fn beyond(own: &[f64], market: &[f64]) -> Vec<f64> {
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    let (x, y) = (mean(own), mean(market));
    let (xy, yy) = own.iter().zip(market).fold((0.0, 0.0), |s, (a, b)| (s.0 + (a - x) * (b - y), s.1 + (b - y).powi(2)));
    let beta = if yy > 0.0 { xy / yy } else { 0.0 };
    own.iter().zip(market).map(|(a, b)| a - beta * b).collect()
}
/// (Sharpe per return, skew, kurtosis). None when nothing moves.
fn shape(r: &[f64]) -> Option<(f64, f64, f64)> {
    let (n, mean) = (r.len() as f64, r.iter().sum::<f64>() / r.len() as f64);
    let m = |k: i32| r.iter().map(|x| (x - mean).powi(k)).sum::<f64>() / n;
    let sd = m(2).sqrt();
    (sd > 1e-12).then(|| (mean / sd, m(3) / sd.powi(3), m(4) / sd.powi(4)))
}

/// sets = the returns of every parameter set on the same days. None with one set or too few days.
pub fn picked_by_luck(sets: &[Vec<f64>]) -> Option<f64> {
    let days = sets.first()?.len();
    if sets.len() < 2 || days < MIN_DAYS || sets.iter().any(|s| s.len() != days) { return None }
    let size = days / PIECES;                                                     // the few days left over at the start are not used
    let parts: Vec<Vec<(f64, f64)>> = sets.iter().map(|s| s[days - size * PIECES..].chunks(size).map(|c| (c.iter().sum(), c.iter().map(|x| x * x).sum())).collect()).collect();
    let n = (size * PIECES / 2) as f64;
    let sharpe = |p: &[(f64, f64)], half: u32| {
        let (a, b) = p.iter().enumerate().filter(|(i, _)| half >> i & 1 == 1).fold((0.0, 0.0), |s, (_, x)| (s.0 + x.0, s.1 + x.1));
        let var = b / n - (a / n) * (a / n);
        if var > 1e-18 { a / n / var.sqrt() } else { 0.0 }
    };
    let (mut all, mut low) = (0.0, 0.0);
    for half in (0..1u32 << PIECES).filter(|h| h.count_ones() as usize == PIECES / 2) {
        let seen: Vec<f64> = parts.iter().map(|p| sharpe(p, half)).collect();
        let best = (0..seen.len()).max_by(|a, b| seen[*a].total_cmp(&seen[*b]).then(b.cmp(a)))?;
        let rest: Vec<f64> = parts.iter().map(|p| sharpe(p, !half & ((1 << PIECES) - 1))).collect();
        let under = rest.iter().enumerate().filter(|(i, _)| *i != best).map(|(_, x)| if *x < rest[best] { 1.0 } else if *x == rest[best] { 0.5 } else { 0.0 }).sum::<f64>();
        all += 1.0;
        if (under + 1.0) / (seen.len() + 1) as f64 <= 0.5 { low += 1.0 }
    }
    Some(low / all)
}

/// What is left of the daily returns after the share of just holding: of this set and of every set measured on the same bars.
pub struct Edge { pub own: Vec<f64>, others: Vec<Vec<f64>> }
/// cost = round trip.
pub fn edge(c: &Candidate, set: &Set, tf: &str, syms: &[(String, Sym)], cost: f64) -> Res<Edge> {
    // to the end of the data, not to the last trade: that is another day for every set
    let (a, z) = syms.iter().map(|x| x.1.span()).fold((f64::MAX, f64::MIN), |s, x| (s.0.min(x.0), s.1.max(x.1)));
    let (a, z) = ((a / DAY).floor() as i64, ((z - 1.0) / DAY).floor() as i64);
    let moves = |c: &[(f64, f64)]| -> Vec<f64> { crate::judge::daily(c, a, z).windows(2).map(|w| if w[0] > 0.0 { w[1] / w[0] - 1.0 } else { 0.0 }).collect() };
    let days = |s: &Set| -> Res<Vec<f64>> {
        let runs = syms.iter().map(|(b, y)| simulate(y, &(c.signal)(&y.sig, &s.p), &s.rules, cost, 0, y.span().0).map_err(|e| format!("{b}: {e}"))).collect::<Res<Vec<_>>>()?;
        Ok(moves(&pool(&runs).equity))
    };
    let own = days(set)?;
    // Sets are compared only where they were measured on the same bars
    let refused = |s: &Set| syms.iter().any(|x| !(c.signal)(&x.1.sig, &s.p).stop.is_empty());      // the calendar of a stock market on a coin: never measured on these bars
    let others = c.sets.iter().filter(|s| (s.tf.is_empty() || s.tf == tf) && s.rules.path == set.rules.path && !refused(s)).map(days).collect::<Res<Vec<_>>>()?;
    // Half the useless rules that only buy looked '95% sure' while the market rose (M110.1): what just holding gave, for the share of it the rule carries, is no skill
    let held: Vec<Vec<f64>> = syms.iter().map(|(_, y)| moves(&y.sig.t.iter().zip(&y.sig.c).map(|x| (x.0 + y.sig.tf - 1.0, *x.1)).collect::<Vec<_>>())).collect();
    let market: Vec<f64> = (0..own.len()).map(|i| held.iter().map(|h| h[i]).sum::<f64>() / held.len() as f64).collect();
    Ok(Edge { own: beyond(&own, &market), others: others.iter().map(|o| beyond(o, &market)).collect() })
}
impl Edge {
    /// How sure it is that this beats the best of `tried` useless tries: (sure, Sharpe, what the best would show), both per day. Err = why it is unknown.
    pub fn sure(&self, tried: usize) -> Result<(f64, f64, f64), String> {
        if self.own.len() < MIN_DAYS { return Err(self.few()) }
        let (s, skew, kurt) = shape(&self.own).ok_or("unknown: the capital never moves")?;
        let l: Vec<f64> = self.others.iter().filter_map(|r| Some(shape(r)?.0)).collect();
        let mean = l.iter().sum::<f64>() / l.len().max(1) as f64;
        let spread = if l.len() > 1 { l.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (l.len() - 1) as f64 } else { 0.0 };
        let floor = best_of(tried, spread.max(1.0 / (self.own.len() - 1) as f64));    // the spread of tries nobody kept is unknown: at least the noise of one measurement
        sure(s, floor, self.own.len(), skew, kurt).map(|p| (p, s, floor)).ok_or_else(|| "unknown".into())
    }
    fn few(&self) -> String { format!("unknown: {} days, at least {MIN_DAYS} are needed", self.own.len()) }
    /// How sure it is that the last `days` alone are worth something: an edge that is over shows there first.
    pub fn recent(&self, days: usize) -> Option<f64> { recent(&self.own, days) }
}
/// How sure it is that the last `days` of r alone are worth more than nothing. None when there are not that many.
pub fn recent(r: &[f64], days: usize) -> Option<f64> {
    let v = r.len().checked_sub(days).filter(|_| days > 1).map(|i| &r[i..])?;
    let (n, mean) = (days as f64, v.iter().sum::<f64>() / days as f64);
    let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
    (sd > 1e-12).then(|| below(mean / (sd / n.sqrt()))).filter(|p| p.is_finite())
}

/// The numbers for reading for one candidate cell. cost = round trip.
pub fn notes(c: &Candidate, set: &Set, tf: &str, syms: &[(String, Sym)], cost: f64) -> Res<Vec<Note>> {
    let e = edge(c, set, tf, syms, cost)?;
    let picked = if e.others.len() < 2 { "one parameter set: nothing was picked".into() } else if e.own.len() < MIN_DAYS { e.few() } else { picked_by_luck(&e.others).map_or("unknown: the sets do not cover the same days".into(), |p| format!("{:.0}% ({} parameter sets)", p * 100.0, e.others.len())) };
    let mut out = vec![Note { name: "the best parameter set is luck", value: picked, rule: "probability of backtest overfitting; below 5% is good, 50% is a coin toss" },
        Note { name: "the past typed in", value: typed(c, set, syms), rule: "the signal of every bar again with all prices times 4, then with all dates 78 weeks later; a rule about price moves decides the same, one about months, holidays or round prices honestly does not" }, days(c, set, syms, cost)?];
    if let Some(n) = take(c, set, syms, cost)? { out.push(n) }
    Ok(out)
}

/// Weeks the dates are moved by: whole weeks, so that weekdays stay, and a year and a half, so that the year and the season both change.
const WEEKS: f64 = 78.0;
/// A power of two: multiplying by it loses no digit, so an honest rule decides exactly the same.
const TIMES: f64 = 4.0;
/// A rule with a date or a price of the past typed in reads no bar of the future, so the look-ahead check lets it through.
fn typed(c: &Candidate, set: &Set, syms: &[(String, Sym)]) -> String {
    let dear = |b: &mut Bars| { for x in b.o.iter_mut().chain(&mut b.h).chain(&mut b.l).chain(&mut b.c) { *x *= TIMES } b.tick *= TIMES };
    let later = |b: &mut Bars| for t in &mut b.t { *t += WEEKS * 7.0 * DAY };
    let all: Vec<Signals> = syms.iter().map(|(_, s)| (c.signal)(&s.sig, &set.p)).collect();
    if let Some(((b, _), g)) = syms.iter().zip(&all).find(|(_, g)| !g.stop.is_empty()) { return format!("unknown: {b}: {}", g.stop) }
    let ask = |change: &dyn Fn(&mut Bars)| -> String {
        let (mut bars, mut first): (usize, Option<f64>) = (0, None);
        for ((b, s), g) in syms.iter().zip(&all) {
            let mut x = s.sig.clone();
            change(&mut x);
            let h = (c.signal)(&x, &set.p);
            if !h.stop.is_empty() { return format!("unknown, {b}: {}", h.stop) }
            let bad = differing(g, &h, s.sig.t.len());
            bars += bad.len();
            if let Some(t) = bad.first().map(|k| s.sig.t[*k]) { first = Some(first.map_or(t, |f: f64| f.min(t))) }
        }
        match first { None => "the same".into(), Some(t) => format!("another decision on {bars} bars, the first on {}", iso_day((t / DAY) as i64)) }
    };
    format!("prices × 4: {} · dates 78 weeks later: {}", ask(&dear), ask(&later))
}
/// Bars on which two signals of the same length act differently. A script's own fills are compared by side, entry and exit bar: their prices differ when the prices do.
fn differing(a: &Signals, b: &Signals, n: usize) -> Vec<usize> {
    let acts = |g: &Signals| -> Vec<(usize, i8, bool)> {
        let mut l: Vec<(usize, i8, bool)> = (0..n).map(|k| (k, g.dir.get(k).copied().unwrap_or(0), g.exit.get(k) == Some(&true) || g.exit_short.get(k) == Some(&true))).filter(|x| x.1 != 0 || x.2).collect();      // no entry for a bar = it does nothing there
        for f in g.fills.iter().flatten() { l.push((f.entry.0, f.side, false)); if let Some(x) = f.exit { l.push((x.0, 0, true)) } }
        l.sort_unstable();
        l
    };
    let (a, b) = (acts(a), acts(b));
    let mut out: Vec<usize> = a.iter().filter(|x| b.binary_search(x).is_err()).chain(b.iter().filter(|x| a.binary_search(x).is_err())).map(|x| x.0).collect();
    out.sort_unstable();
    out.dedup();
    out
}
fn total(syms: &[(String, Sym)], c: &Candidate, set: &Set, cost: f64, through: f64) -> Res<Vec<crate::sim::Trade>> {
    Ok(syms.iter().map(|(b, s)| Ok(simulate_through(s, &(c.signal)(&s.sig, &set.p), &set.rules, cost, 0, s.span().0, through).map_err(|e| format!("{b}: {e}"))?.trades)).collect::<Res<Vec<_>>>()?.concat())
}
/// Thirty coins bought on the same five days are five events, not 150 trades.
fn days(c: &Candidate, set: &Set, syms: &[(String, Sym)], cost: f64) -> Res<Note> {
    let mut by: BTreeMap<i64, f64> = BTreeMap::new();
    let t = total(syms, c, set, cost, 0.0)?;
    for x in &t { *by.entry((x.entry_t / DAY).floor() as i64).or_default() += x.ret * 100.0 }
    let mut best: Vec<f64> = by.values().copied().collect();
    best.sort_by(|a, b| b.total_cmp(a));
    let all: f64 = best.iter().sum();
    let value = match (t.len(), by.len()) {
        (0, _) => "no trades".into(),
        (n, d @ 1..=2) => format!("{n} trades opened on {d} days · nothing left without the best two days"),
        (n, d) => format!("{n} trades opened on {d} days · {:+.1}% without the best two days (all {all:+.1}%)", best[2..].iter().sum::<f64>()),
    };
    Ok(Note { name: "days instead of trades", value, rule: "trades opened on one day are one event; the sum of trade returns without the two days that gave most" })
}
/// None when the rule has no take-profit.
fn take(c: &Candidate, set: &Set, syms: &[(String, Sym)], cost: f64) -> Res<Option<Note>> {
    let note = |value: String| Some(Note { name: "take-profit traded through", value, rule: "the sum of trade returns when a take-profit fills only after the price went that far beyond it; the verdict counts a touch as filled" });
    if set.rules.take <= 0.0 { return Ok(if syms.iter().any(|(_, s)| (c.signal)(&s.sig, &set.p).inside > 0) { note("unknown: the script fills its lines by itself".into()) } else { None }) }
    if total(syms, c, set, cost, 0.0)?.is_empty() { return Ok(note("no trades".into())) }
    let sum = |x: f64| -> Res<f64> { Ok(total(syms, c, set, cost, x)?.iter().map(|t| t.ret * 100.0).sum()) };
    Ok(note(format!("{:+.1}% at 0.05% · {:+.1}% at 0.20% (touched {:+.1}%)", sum(0.0005)?, sum(0.002)?, sum(0.0)?)))
}
