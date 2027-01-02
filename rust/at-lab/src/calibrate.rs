//! How often the judge itself is wrong (M110.1, docs/2027-01-01-m110-judge-calibration.md). It judges rules that are worthless by construction and counts the passes, then rules with a real edge of known size and counts the misses.
//! The axes are the judge's own (`judge::axes`), not a copy. Nothing is written to the book of tries: no idea is tried here.
use crate::candidates::{find, Candidate, Set};
use crate::data::{load, Bars, Sym};
use crate::judge::{axes, fee, word, SLIP};
use crate::matrix::spread;
use crate::sim::{pool, simulate, stats, Rules, Signals, PLAIN};
use crate::{trials, Res};
use std::collections::BTreeMap;
use std::path::PathBuf;

const YEAR: f64 = 365.0 * 86400.0;
/// Bars a planted trend keeps its direction, on average.
const LASTS: f64 = 40.0;
/// A rule without skill holds this many bars and enters on one bar in as many.
const HOLD: usize = 10;
/// How many useless rules one is picked from.
const MANY: usize = 20;

pub struct Ask { pub data: PathBuf, pub venue: String, pub market: String, pub target: String, pub tf: String, pub rules: Vec<String>, pub runs: usize, pub workers: usize, pub now: f64 }
/// What is judged. trend = size of the planted drift in parts of the usual move of a bar (0 = none).
#[derive(Clone, Debug)]
enum Job { Blind { side: f64, pick: usize }, Toss { rule: &'static str, trend: f64 } }

/// A number in 0–1 for two whole numbers, always the same.
fn dice(a: u64, b: u64) -> f64 { let z = a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_add(0xD1B5_4A32_D192_ED03).wrapping_mul(0xBF58_476D_1CE4_E5B9); let z = (z ^ (z >> 30)).wrapping_mul(0x94D0_49BB_1331_11EB); let z = (z ^ (z >> 27)).wrapping_mul(0xBF58_476D_1CE4_E5B9); ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64 }

/// Enters by dice and by nothing else. p = [seed, 1 = long only · 0 = both sides].
fn blind(b: &Bars, p: &[f64; 4]) -> Signals {
    let (seed, bar) = (p[0] as u64, |i: usize| (b.t[i] / b.tf) as u64);
    Signals { dir: (0..b.t.len()).map(|i| if dice(seed, bar(i)) >= 1.0 / HOLD as f64 { 0 } else if p[1] == 1.0 || dice(seed + 1_000_000_007, bar(i)) < 0.5 { 1 } else { -1 }).collect(), ..Default::default() }
}

/// The same bars with the direction of every bar tossed anew: the size of the moves, their clusters, the wicks and the rise over all the years stay, what came before says nothing about what comes next. All symbols get the same toss, so that they still move together.
/// trend: on top of it a drift that keeps its direction for a while and is worth this part of the usual move.
pub fn toss(b: &Bars, seed: u64, trend: f64) -> Bars {
    let n = b.t.len();
    let mean = (b.c[n - 1] / b.c[0]).ln() / (n - 1) as f64;
    let sd = (b.c.windows(2).map(|w| ((w[1] / w[0]).ln() - mean).powi(2)).sum::<f64>() / (n - 1) as f64).sqrt();
    let (mut out, mut last, mut way) = (b.clone(), b.c[0], 1.0);
    for i in 1..n {
        let bar = (b.t[i] / b.tf) as u64;
        if dice(seed + 11, bar) < 1.0 / LASTS { way = -way }
        let (flip, add) = (dice(seed, bar) < 0.5, mean + way * trend * sd);
        let at = |x: f64| { let d = (x / b.c[i - 1]).ln() - mean; let p = last * (if flip { -d } else { d } + add).exp(); if b.tick > 0.0 { ((p / b.tick).round() * b.tick).max(b.tick) } else { p } };      // on the price steps of the real bars: a script takes a price between two steps for a fill inside the bar
        let (h, l) = (at(b.h[i]), at(b.l[i]));
        (out.o[i], out.h[i], out.l[i], out.c[i]) = (at(b.o[i]), h.max(l), h.min(l), at(b.c[i]));
        last = out.c[i];
    }
    out
}

/// One judged rule: axis → passed, and what the whole said.
struct Seen { ok: BTreeMap<&'static str, bool>, apr: f64 }

fn one(c: &Candidate, set: &Set, all: &[(String, Sym)], cost: f64, fee: f64, tried: usize, tf: &str) -> Res<Seen> {
    let cut = all.iter().map(|x| x.1.span().1).fold(f64::MAX, f64::min) - YEAR;
    let seen: Vec<(String, Sym)> = all.iter().map(|(b, s)| (b.clone(), s.until(cut))).collect();
    let run = pool(&seen.iter().map(|(_, s)| simulate(s, &(c.signal)(&s.sig, &set.p), &set.rules, cost, 0, s.span().0)).collect::<Res<Vec<_>>>()?);
    let st = stats(&run);
    // Another exchange shows nearly the same prices, so it nearly always agrees: the same number twice
    let venues: Vec<(String, Option<f64>)> = ["here", "there"].map(|v| (v.to_string(), Some(st.calmar))).into();
    let l = axes(c, set, &seen, fee, &venues, &[], 1.0, tried, 1)?;
    let mut ok: BTreeMap<&'static str, bool> = l.iter().filter(|a| a.name != "correlation with operation").map(|a| (a.name, word(a) == "pass")).collect();
    let whole = |care: bool| l.iter().filter(|a| a.name != "correlation with operation").all(|a| word(a) == "pass" || care && word(a) == "caution");
    let (n, sum) = trials::since(c, set, all, 2.0 * fee + SLIP[1], cut)?;
    let last = n >= trials::FEW && sum > 0.0;
    ok.insert("~ the closed last year", last);
    ok.insert("= pass or caution, before the last year", whole(true));
    ok.insert("= pass or caution, with the last year", whole(true) && last);
    ok.insert("= pass, with the last year", whole(false) && last);
    let sure = crate::overfit::notes(c, set, tf, &seen, cost, tried)?.first().and_then(|n| n.value.split('%').next()?.parse::<f64>().ok());      // 'unknown: …' is no number
    ok.insert("~ deflated Sharpe 95% sure", sure.is_some_and(|x| x >= 95.0));
    Ok(Seen { ok, apr: st.apr })
}

/// On the stored prices, without the last closed year (that one stays closed here too).
pub fn run(a: &Ask) -> Res<String> {
    let cut = trials::cut(a.now);
    let real = a.target.split('+').map(|b| Ok((b.to_string(), load(&a.data, (&a.venue, &a.market, b), &a.tf, "", a.now).map_err(|e| format!("{b}: {e:?}"))?.until(cut)))).collect::<Res<Vec<(String, Sym)>>>()?;
    measure(a, &real)
}
/// Judges everything and returns the table. A run that cannot be judged is an error, never a silent 'did not pass'.
pub fn measure(a: &Ask, real: &[(String, Sym)]) -> Res<String> {
    if a.runs < 2 || a.rules.is_empty() || real.is_empty() { return Err("at least 2 runs, one rule and one symbol".into()) }
    let fee = fee(&a.venue, &a.market);
    let cost = 2.0 * fee + SLIP[0];
    let rules = a.rules.iter().map(|r| { let c = find(r).ok_or_else(|| format!("{r}: not a candidate"))?; if let Some(w) = c.not_for(&a.market, &a.tf) { return Err(format!("{r}: {w}")) } Ok(c.id) }).collect::<Res<Vec<&'static str>>>()?;
    let mut kinds: Vec<(String, Job)> = vec![("no skill, long".into(), Job::Blind { side: 1.0, pick: 1 }), ("no skill, both ways".into(), Job::Blind { side: 0.0, pick: 1 }), (format!("best of {MANY} without skill, long"), Job::Blind { side: 1.0, pick: MANY })];
    for r in rules { for t in [0.0, 0.05, 0.1, 0.15, 0.2, 0.3] { kinds.push((format!("{r}, {}", if t == 0.0 { "nothing to find".into() } else { format!("trend {t}") }), Job::Toss { rule: r, trend: t })) } }
    let jobs: Vec<(usize, u64)> = (0..kinds.len()).flat_map(|k| (0..a.runs as u64).map(move |s| (k, s))).collect();
    let hold: &'static Rules = Box::leak(Box::new(Rules { hold: HOLD, ..PLAIN }));
    let got = spread("calibration", a.workers, &jobs, |(k, s)| -> Res<Seen> {
        match &kinds[*k].1 {
            Job::Blind { side, pick } => {
                // the program ends after this: the few bytes of each set are left behind
                let sets: &'static [Set] = Box::leak((0..*pick as u64).map(|i| Set { name: "blind", tf: "", p: [(s * 1000 + i) as f64, *side, 0.0, 0.0], rules: *hold }).collect::<Vec<_>>().into_boxed_slice());
                let c = Candidate { id: "blind", what: "", market: "", sets, signal: blind };
                let end = real.iter().map(|x| x.1.span().1).fold(f64::MAX, f64::min) - YEAR;
                let score = |p: &Set| -> Res<f64> { Ok(stats(&pool(&real.iter().map(|(_, y)| { let y = y.until(end); simulate(&y, &blind(&y.sig, &p.p), &p.rules, cost, 0, y.span().0) }).collect::<Res<Vec<_>>>()?)).sharpe) };
                let best = if *pick == 1 { 0 } else { let l = sets.iter().map(score).collect::<Res<Vec<f64>>>()?; (0..l.len()).max_by(|x, y| l[*x].total_cmp(&l[*y])).unwrap_or(0) };      // never empty
                one(&c, &sets[best], real, cost, fee, *pick, &a.tf)
            }
            Job::Toss { rule, trend } => {
                let c = find(rule).ok_or("the rule is gone")?;
                let set = c.sets.iter().find(|s| s.tf.is_empty() || s.tf == a.tf).ok_or("no parameter set")?;
                let made: Vec<(String, Sym)> = real.iter().map(|(b, y)| { let bars = toss(&y.sig, *s, *trend); (b.clone(), Sym { path: bars.clone(), sig: bars, ..y.clone() }) }).collect();
                one(c, set, &made, cost, fee, 1, &a.tf)
            }
        }.map_err(|e| format!("{} run {s}: {e}", kinds[*k].0))
    }).into_iter().collect::<Res<Vec<Seen>>>()?;
    let of = |k: usize| &got[k * a.runs..(k + 1) * a.runs];
    let line = |n: &str, f: &dyn Fn(usize) -> String| format!("| {n} | {} |\n", (0..kinds.len()).map(f).collect::<Vec<_>>().join(" | "));
    let mut md = format!("# How often the judge is wrong: {}/{} {} {}, {} runs per column\n\nShare of the runs that pass. Without an edge every pass is a mistake, with a trend every pass is a find. '=' is the whole verdict, '~' is measured here only.\n\n", a.venue, a.market, a.target, a.tf, a.runs);
    md += &line("check", &|k| kinds[k].0.clone());
    md += &format!("|---|{}\n", "---|".repeat(kinds.len()));
    md += &line("yearly return, median", &|k| { let mut v: Vec<f64> = of(k).iter().map(|s| s.apr).collect(); v.sort_by(f64::total_cmp); format!("{:+.1}%", v[v.len() / 2]) });
    for n in got[0].ok.keys() { md += &line(n, &|k| format!("{:.1}%", 100.0 * of(k).iter().filter(|s| s.ok.get(n) == Some(&true)).count() as f64 / a.runs as f64)) }
    Ok(md)
}
