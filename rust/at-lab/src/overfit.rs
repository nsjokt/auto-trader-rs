//! Two numbers about luck, for reading next to a verdict — no check of it (that would be the user's decision).
//! Deflated Sharpe (Bailey, López de Prado 2014): how sure the profit per risk is above what the best of that many useless tries would show.
//! Overfitting probability (Bailey, Borwein, López de Prado, Zhu 2015): how often the parameter set that was best on one half of the time is in the lower half of all sets on the other.
use crate::candidates::{Candidate, Set};
use crate::data::Sym;
use crate::sim::{pool, simulate};
use crate::Res;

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

/// Both numbers for one candidate cell. cost = round trip. tried = things tried for this idea so far.
pub fn notes(c: &Candidate, set: &Set, tf: &str, syms: &[(String, Sym)], cost: f64, tried: usize) -> Res<Vec<Note>> {
    // to the end of the data, not to the last trade: that is another day for every set
    let (a, z) = syms.iter().map(|x| x.1.span()).fold((f64::MAX, f64::MIN), |s, x| (s.0.min(x.0), s.1.max(x.1)));
    let moves = |c: &[(f64, f64)]| -> Vec<f64> { crate::judge::daily(c, (a / DAY).floor() as i64, ((z - 1.0) / DAY).floor() as i64).windows(2).map(|w| if w[0] > 0.0 { w[1] / w[0] - 1.0 } else { 0.0 }).collect() };
    let days = |s: &Set| -> Res<Vec<f64>> {
        let runs = syms.iter().map(|(b, y)| simulate(y, &(c.signal)(&y.sig, &s.p), &s.rules, cost, 0, y.span().0).map_err(|e| format!("{b}: {e}"))).collect::<Res<Vec<_>>>()?;
        Ok(moves(&pool(&runs).equity))
    };
    let own = days(set)?;
    // Sets are compared only where they were measured on the same bars
    let others = c.sets.iter().filter(|s| (s.tf.is_empty() || s.tf == tf) && s.rules.path == set.rules.path).map(days).collect::<Res<Vec<_>>>()?;
    let few = || format!("unknown: {} days, at least {MIN_DAYS} are needed", own.len());
    // Half the useless rules that only buy looked '95% sure' while the market rose (M110.1): what just holding gave, for the share of it the rule carries, is no skill
    let held: Vec<Vec<f64>> = syms.iter().map(|(_, y)| moves(&y.sig.t.iter().zip(&y.sig.c).map(|x| (x.0 + y.sig.tf - 1.0, *x.1)).collect::<Vec<_>>())).collect();
    let market: Vec<f64> = (0..own.len()).map(|i| held.iter().map(|h| h[i]).sum::<f64>() / held.len() as f64).collect();
    let (own, others) = (beyond(&own, &market), others.iter().map(|o| beyond(o, &market)).collect::<Vec<_>>());
    let luck = if own.len() < MIN_DAYS { few() } else { match shape(&own) {
        None => "unknown: the capital never moves".into(),
        Some((s, skew, kurt)) => {
            let l: Vec<f64> = others.iter().filter_map(|r| Some(shape(r)?.0)).collect();
            let mean = l.iter().sum::<f64>() / l.len().max(1) as f64;
            let spread = if l.len() > 1 { l.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (l.len() - 1) as f64 } else { 0.0 };
            let floor = best_of(tried, spread.max(1.0 / (own.len() - 1) as f64));    // the spread of tries nobody kept is unknown: at least the noise of one measurement
            let year = 365.0f64.sqrt();
            sure(s, floor, own.len(), skew, kurt).map_or("unknown".into(), |p| format!("{:.0}% sure (Sharpe {:.2} a year, the best of {tried} useless tries would show {:.2})", p * 100.0, s * year, floor * year))
        }
    } };
    let picked = if others.len() < 2 { "one parameter set: nothing was picked".into() } else if own.len() < MIN_DAYS { few() } else { picked_by_luck(&others).map_or("unknown: the sets do not cover the same days".into(), |p| format!("{:.0}% ({} parameter sets)", p * 100.0, others.len())) };
    Ok(vec![Note { name: "better than luck after that many tries", value: luck, rule: "deflated Sharpe ratio of what is left after the share of just holding; 95% is the usual bar" }, Note { name: "the best parameter set is luck", value: picked, rule: "probability of backtest overfitting; below 5% is good, 50% is a coin toss" }])
}
