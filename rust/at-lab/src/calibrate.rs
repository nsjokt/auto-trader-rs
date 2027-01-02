//! How often the judge itself is wrong (M110.1, docs/2027-01-01-m110-judge-calibration.md). It judges rules that are worthless by construction and counts the passes, then rules with a real edge of known size and counts the misses.
//! The checks are the judge's own (`checks`), not a copy, and every set of them in `config/judge.yaml` is counted: so a set can be compared with the one in use before it is taken. Nothing is written to the book of tries: no idea is tried here.
use crate::candidates::{find, Candidate, Set};
use crate::data::{load, Bars, Sym};
use crate::checks::{self, Case, Given, Plans};
use crate::judge::{fee, verdict, word, Axis, SLIP};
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

pub struct Ask { pub data: PathBuf, pub venue: String, pub market: String, pub target: String, pub tf: String, pub rules: Vec<String>, pub runs: usize, /** number of the first run: other numbers, other draws */ pub first: u64, pub workers: usize, pub now: f64, pub plans: Plans }
/// What is judged. trend = size of the planted drift in parts of the usual move of a bar (0 = none), when = where it is planted.
#[derive(Clone, Debug)]
enum Job { Blind { side: f64, pick: usize }, Toss { rule: &'static str, trend: f64, when: When } }
/// Everywhere · only in the first half · only in the second year (365 bars) · until two years or one year before the closed last year — of the time all symbols have bars in.
#[derive(Clone, Copy, Debug)]
enum When { Always, Half, Year, Late, Last }
/// A number in 0–1 for two whole numbers, always the same.
fn dice(a: u64, b: u64) -> f64 { let z = a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_add(0xD1B5_4A32_D192_ED03).wrapping_mul(0xBF58_476D_1CE4_E5B9); let z = (z ^ (z >> 30)).wrapping_mul(0x94D0_49BB_1331_11EB); let z = (z ^ (z >> 27)).wrapping_mul(0xBF58_476D_1CE4_E5B9); ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64 }

/// Enters by dice and by nothing else. p = [seed, 1 = long only · 0 = both sides].
fn blind(b: &Bars, p: &[f64; 4]) -> Signals {
    let (seed, bar) = (p[0] as u64, |i: usize| (b.t[i] / b.tf) as u64);
    Signals { dir: (0..b.t.len()).map(|i| if dice(seed, bar(i)) >= 1.0 / HOLD as f64 { 0 } else if p[1] == 1.0 || dice(seed + 1_000_000_007, bar(i)) < 0.5 { 1 } else { -1 }).collect(), ..Default::default() }
}

/// The same bars with the direction of every bar tossed anew: the size of the moves, their clusters, the wicks and the rise over all the years stay, what came before says nothing about what comes next. All symbols get the same toss, so that they still move together.
/// trend: on top of it a drift that keeps its direction for a while and is worth this part of the usual move.
pub fn toss(b: &Bars, seed: u64, trend: f64) -> Bars { toss_in(b, seed, trend, f64::MIN..f64::MAX) }
/// The same with the drift only in the bars that start within `on`.
pub fn toss_in(b: &Bars, seed: u64, trend: f64, on: std::ops::Range<f64>) -> Bars {
    let n = b.t.len();
    let mean = (b.c[n - 1] / b.c[0]).ln() / (n - 1) as f64;
    let sd = (b.c.windows(2).map(|w| ((w[1] / w[0]).ln() - mean).powi(2)).sum::<f64>() / (n - 1) as f64).sqrt();
    let (mut out, mut last, mut way) = (b.clone(), b.c[0], 1.0);
    for i in 1..n {
        let bar = (b.t[i] / b.tf) as u64;
        if dice(seed + 11, bar) < 1.0 / LASTS { way = -way }
        let (flip, add) = (dice(seed, bar) < 0.5, mean + if on.contains(&b.t[i]) { way * trend * sd } else { 0.0 });
        let at = |x: f64| { let d = (x / b.c[i - 1]).ln() - mean; let p = last * (if flip { -d } else { d } + add).exp(); if b.tick > 0.0 { ((p / b.tick).round() * b.tick).max(b.tick) } else { p } };      // on the price steps of the real bars: a script takes a price between two steps for a fill inside the bar
        let (h, l) = (at(b.h[i]), at(b.l[i]));
        (out.o[i], out.h[i], out.l[i], out.c[i]) = (at(b.o[i]), h.max(l), h.min(l), at(b.c[i]));
        last = out.c[i];
    }
    out
}

/// One judged rule: check, or a whole verdict ('='), → passed.
struct Seen { ok: BTreeMap<String, bool>, apr: f64 }

fn one(c: &Candidate, set: &Set, all: &[(String, Sym)], cost: f64, fee: f64, tried: usize, tf: &str, plans: &Plans) -> Res<Seen> {
    let cut = all.iter().map(|x| x.1.span().1).fold(f64::MAX, f64::min) - YEAR;
    let seen: Vec<(String, Sym)> = all.iter().map(|(b, s)| (b.clone(), s.until(cut))).collect();
    let run = pool(&seen.iter().map(|(_, s)| simulate(s, &(c.signal)(&s.sig, &set.p), &set.rules, cost, 0, s.span().0)).collect::<Res<Vec<_>>>()?);
    let st = stats(&run);
    // Another exchange shows nearly the same prices, so it nearly always agrees: the same number twice
    let venues: Vec<(String, Option<f64>)> = ["here", "there"].map(|v| (v.to_string(), Some(st.calmar))).into();
    let given = Given { c, set, tf, syms: &seen, fee, venues: &venues, ops: &[], limit: 1.0, tried, workers: 1 };
    let case = Case::new(&given)?;
    let (n, gain) = trials::since(c, set, all, 2.0 * fee + SLIP[1], cut)?;
    let sure = crate::overfit::edge(c, set, tf, all, cost)?.recent(checks::YEAR);
    let mut ok = BTreeMap::new();
    for p in &plans.all {
        // no running strategy stands beside an invented one
        let l: Vec<Axis> = case.axes(p).into_iter().filter(|a| a.name != "correlation with operation").collect();
        let (whole, last) = (["pass", "caution"].contains(&verdict(&l)), n >= trials::FEW && trials::held(gain, sure, p.limit(&checks::CLOSED)));
        if p.name == plans.used {
            ok.extend(l.iter().map(|a| (a.name.to_string(), word(a) == "pass")));
            ok.insert(checks::CLOSED.name.into(), last);
        }
        ok.insert(format!("= {}, before the last year", p.name), whole);
        ok.insert(format!("= {}, with the last year", p.name), whole && last);
    }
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
    for r in rules { for t in [0.0, 0.05, 0.1, 0.15, 0.2, 0.3] { kinds.push((format!("{r}, {}", if t == 0.0 { "nothing to find".into() } else { format!("trend {t}") }), Job::Toss { rule: r, trend: t, when: When::Always })) }
        kinds.push((format!("{r}, edge died halfway"), Job::Toss { rule: r, trend: 0.3, when: When::Half }));
        kinds.push((format!("{r}, edge died two years before the end"), Job::Toss { rule: r, trend: 0.3, when: When::Late }));
        kinds.push((format!("{r}, edge died a year before the end"), Job::Toss { rule: r, trend: 0.3, when: When::Last }));
        kinds.push((format!("{r}, edge in one year only"), Job::Toss { rule: r, trend: 0.6, when: When::Year })) }
    let (from, to) = real.iter().map(|x| (x.1.sig.t[0], x.1.span().1)).fold((f64::MIN, f64::MAX), |s, x| (s.0.max(x.0), s.1.min(x.1)));
    let jobs: Vec<(usize, u64)> = (0..kinds.len()).flat_map(|k| (a.first..a.first + a.runs as u64).map(move |s| (k, s))).collect();
    let tf = real[0].1.sig.tf;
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
                one(&c, &sets[best], real, cost, fee, *pick, &a.tf, &a.plans)
            }
            Job::Toss { rule, trend, when } => {
                let c = find(rule).ok_or("the rule is gone")?;
                let set = c.sets.iter().find(|s| s.tf.is_empty() || s.tf == a.tf).ok_or("no parameter set")?;
                let on = match when { When::Always => f64::MIN..f64::MAX, When::Half => f64::MIN..(from + to) / 2.0, When::Late => f64::MIN..to - 3.0 * YEAR, When::Last => f64::MIN..to - 2.0 * YEAR, When::Year => from + 365.0 * tf..from + 730.0 * tf };
                let made: Vec<(String, Sym)> = real.iter().map(|(b, y)| { let bars = toss_in(&y.sig, *s, *trend, on.clone()); (b.clone(), Sym { path: bars.clone(), sig: bars, ..y.clone() }) }).collect();
                one(c, set, &made, cost, fee, 1, &a.tf, &a.plans)
            }
        }.map_err(|e| format!("{} run {s}: {e}", kinds[*k].0))
    }).into_iter().collect::<Res<Vec<Seen>>>()?;
    let of = |k: usize| &got[k * a.runs..(k + 1) * a.runs];
    let line = |n: &str, f: &dyn Fn(usize) -> String| format!("| {n} | {} |\n", (0..kinds.len()).map(f).collect::<Vec<_>>().join(" | "));
    let mut md = format!("# How often the judge is wrong: {}/{} {} {}, {} runs per column, numbered from {}\n\nShare of the runs that pass. Without an edge, or with one that is over, every pass is a mistake; with a trend every pass is a find. '=' is a whole verdict (pass or caution) by one set of checks of config/judge.yaml; in use is `{}`.\n\n", a.venue, a.market, a.target, a.tf, a.runs, a.first, a.plans.used);
    md += &line("check", &|k| kinds[k].0.clone());
    md += &format!("|---|{}\n", "---|".repeat(kinds.len()));
    md += &line("yearly return, median", &|k| { let mut v: Vec<f64> = of(k).iter().map(|s| s.apr).collect(); v.sort_by(f64::total_cmp); format!("{:+.1}%", v[v.len() / 2]) });
    for n in got[0].ok.keys() { md += &line(n, &|k| format!("{:.1}%", 100.0 * of(k).iter().filter(|s| s.ok.get(n) == Some(&true)).count() as f64 / a.runs as f64)) }
    Ok(md)
}
