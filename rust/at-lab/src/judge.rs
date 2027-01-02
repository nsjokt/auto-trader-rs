//! Promotion verdict (M104.2) — measures one parameter set of a candidate on every axis and writes pass, fail or unknown. Nothing beyond the verdict: no config, waiting list or ledger is written.
//! Thresholds = the old validate_candidate and strategy_promotion (marked 'tool') and the skill strategy-validation ('skill'). Where the two differ none is picked: both lines must be passed.
use crate::trials::{self, Book};
use crate::candidates::{find, Candidate, Set};
use crate::data::{load, Bars, No, Sym};
use crate::matrix::{self, spread, Ask, State};
use crate::sim::{pool, simulate, stats, Run, Signals, INIT};
use crate::Res;
use at_engines::spec::{days, iso_day};
use at_ops::settle::{strategies, trade};
use at_ops::text::meta;
use at_runtime::replay::{iso_naive, parse_iso};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const DAY: f64 = 86400.0;
const MIN_TRADES: usize = 20;
const MIN_BARS: usize = 260;
/// Round-trip slippage on top of the fee: normal · the tool's stress · the upper end of the skill's 'real cost' (0.3 % per side).
pub(crate) const SLIP: [f64; 3] = [0.002, 0.004, 0.006];
const PLACEBOS: usize = 1000;
const LOOKS: usize = 50;
const SEED: u64 = 52;

/// One axis. ok = None is unknown (could not be measured) — not a pass.
#[derive(Clone, Debug)]
pub struct Axis { pub name: &'static str, pub value: String, pub rule: String, pub from: &'static str, pub ok: Option<bool> }
/// Equity curve of one operating engine (s, capital). mark = with open holdings valued (None without daily bars), end = when the settlement ended.
#[derive(Clone, Debug)]
pub struct Op { pub name: String, pub real: Vec<(f64, f64)>, pub mark: Option<Vec<(f64, f64)>>, pub end: f64 }

/// The axis that, missed, is no fail but a 'caution' a person looks at (user decision 30, 12-27) — an engine on paper today does not reach 20 trades either.
const CARE: &str = "concentration (20 trades)";
pub fn word(a: &Axis) -> &'static str { match a.ok { Some(true) => "pass", Some(false) if a.name == CARE => "caution", Some(false) => "fail", None => "unknown" } }
/// Anything but pass is not registered. caution = every other axis passed → the user is asked.
pub fn verdict(l: &[Axis]) -> &'static str {
    ["fail", "unknown", "caution"].into_iter().find(|w| l.iter().any(|a| word(a) == *w)).unwrap_or(if l.is_empty() { "unknown" } else { "pass" })
}
/// Fee per side (the value of the engine spec; futures take the dearer one). A tax on selling is spread over both sides.
pub fn fee(venue: &str, market: &str) -> f64 { (if (venue, market) == ("binance", "spot") { 0.001 } else { 0.0005 }) + at_data::venue::sale_tax(venue, market) / 2.0 }

fn sum(v: impl Iterator<Item = f64>) -> f64 { v.sum::<f64>() * 100.0 }
fn date(t: f64) -> String { iso_day((t / DAY).floor() as i64) }

/// Concentration in time, T1–T6. pnl = (exit time, profit); every calendar year and month from the first exit to the last counts (a month without a trade breaks a losing run). Each year and month is measured on the capital held when it begins, so the years weigh alike though the capital grows.
pub fn time_axes(pnl: &[(f64, f64)], seed: f64) -> Vec<Axis> {
    let mut by: BTreeMap<(i32, i32), f64> = BTreeMap::new();
    for (t, p) in pnl { let d = date(*t); *by.entry((d[..4].parse().unwrap_or(0), d[5..7].parse().unwrap_or(0))).or_default() += p }      // text made by iso_day, always readable
    let axis = |name, value, rule: &str, ok| Axis { name, value, rule: rule.into(), from: "tool, skill", ok };
    let (Some(a), Some(z)) = (by.keys().next().copied(), by.keys().next_back().copied()) else { return ["T1", "T2", "T3", "T4", "T5", "T6"].map(|n| axis(n, "no trades".into(), "", None)).into() };
    let year: Vec<f64> = (a.0..=z.0).map(|y| by.range((y, 0)..(y + 1, 0)).map(|x| x.1).sum()).collect();
    let mut held = seed;
    let back: Vec<f64> = year.iter().map(|p| { let r = if held > 0.0 { p / held } else { -1.0 }; held += p; r }).collect();
    let (n, sum, best) = (year.len(), back.iter().sum::<f64>(), back.iter().fold(f64::MIN, |m, x| m.max(*x)));
    let won = held > seed && sum > 0.0;                                          // the percentages alone can add up to a gain while money was lost
    let (mut cap, mut worst, mut run, mut most, mut at) = (seed, 0.0f64, 0, 0, a);
    while at <= z {
        let p = by.get(&at).copied().unwrap_or(0.0);
        worst = worst.min(if cap > 0.0 { p / cap } else { f64::MIN });
        run = if p < 0.0 { run + 1 } else { 0 };
        most = most.max(run);
        cap += p;
        at = if at.1 == 12 { (at.0 + 1, 1) } else { (at.0, at.1 + 1) };
    }
    let lost = year.iter().filter(|x| **x < 0.0).count();
    let rest = if n > 1 { (sum - best) / (n - 1) as f64 } else { f64::MIN };
    let long = n >= 4;                                                           // with too few years T1–T5 are held back, not failed — neither is a pass
    let hold = |x: bool| long.then_some(x);
    vec![axis("T1 share of the best year", if won { format!("{:.0}%", best / sum * 100.0) } else { "no money made".into() }, "≤ 50%", hold(won && best / sum <= 0.5)),
        axis("T2 yearly return without that year", if n > 1 { format!("{:+.1}%", rest * 100.0) } else { "only one year".into() }, "> 3%", hold(rest > 0.03)),
        axis("T3 losing years", format!("{lost}/{n}"), "≤ 1/3", hold(lost * 3 <= n)),
        axis("T4 worst month", format!("{:+.1}%", worst * 100.0), "> -15%", hold(worst > -0.15)),
        axis("T5 losing months in a row", most.to_string(), "≤ 6", hold(most <= 6)),
        axis("T6 calendar years", n.to_string(), "≥ 4 (with fewer, T1~T5 are on hold)", long.then_some(true))]
}

/// Bars that saw the future: (how many, the first index) where the signal from bars up to k differs from the signal from all of them.
pub fn looks_ahead(signal: fn(&Bars, &[f64; 4]) -> Signals, b: &Bars, p: &[f64; 4], workers: usize) -> (usize, Option<usize>) {
    let (n, all) = (b.t.len(), signal(b, p));
    let step = (n / (workers.max(1) * 8)).max(1);
    let jobs: Vec<usize> = (0..n).step_by(step).collect();
    let bad: Vec<usize> = spread("look-ahead check", workers, &jobs, |a| {
        let mut x = b.clone();
        x.cut(*a);
        (*a..(a + step).min(n)).filter(|k| {
            x.push(b.t[*k], b.row(*k));
            x.rate.extend(b.rate.get(*k));
            differs(&signal(&x, p), &all, *k)
        }).collect::<Vec<_>>()
    }).concat();
    (bad.len(), bad.first().copied())
}

/// Is the signal of bar k, made from the bars up to it (g), another one than from all bars?
fn differs(g: &Signals, all: &Signals, k: usize) -> bool {
    g.fills.is_none() && g.dir.len() != k + 1 || g.dir.last() != all.dir.get(k) || g.exit.get(k) != all.exit.get(k)
        || g.stop != all.stop || [g, all].map(|g| g.fills.as_ref().map(|f| f.iter().filter_map(|f| f.upto(k)).collect::<Vec<_>>())).windows(2).any(|w| w[0] != w[1])
}
/// The same question asked at a few bars only, for the matrix: where the signal acts (a peek shows there) and evenly over the rest. → first bar that saw the future.
/// shortcut: finding nothing here proves nothing, the verdict asks at every bar.
pub fn peeks(signal: fn(&Bars, &[f64; 4]) -> Signals, b: &Bars, p: &[f64; 4], all: &Signals) -> Option<usize> {
    let n = b.t.len();
    let mut act: Vec<usize> = (0..n).filter(|k| all.dir.get(*k).is_some_and(|d| *d != 0) || all.exit.get(*k) == Some(&true)).collect();
    for f in all.fills.iter().flatten() { for i in [Some(f.entry.0), f.exit.map(|x| x.0)].into_iter().flatten() { act.extend([i.saturating_sub(1), i]) } }
    let some = |l: Vec<usize>| -> Vec<usize> { let step = l.len().div_ceil(LOOKS).max(1); l.into_iter().step_by(step).collect() };
    let mut at = [some(act), some((0..n).collect())].concat();
    at.sort_unstable();
    at.dedup();
    at.into_iter().filter(|k| *k < n).find(|k| { let mut x = b.clone(); x.cut(k + 1); differs(&signal(&x, p), all, *k) })
}

/// Placebo: shifts the trade schedule of all symbols by the same amount (sides and bars held stay) and trades from open to open. p = share with a mean at or above the real one.
pub fn placebo(syms: &[(String, Sym)], runs: &[Run], cost: f64, times: usize) -> Option<f64> {
    let n: usize = runs.iter().map(|r| r.trades.len()).sum();
    let real = runs.iter().flat_map(|r| &r.trades).map(|t| t.ret).sum::<f64>() / n as f64;
    if !real.is_finite() { return None }
    let coins: Vec<(Vec<f64>, &Sym, usize)> = syms.iter().map(|(_, s)| {
        let mut o = s.path.o.clone();
        for i in (0..o.len() - 1).rev() { if o[i].is_nan() { o[i] = o[i + 1] } }   // if the exchange was closed then, the first open after it
        (o, s, s.path.t.partition_point(|t| *t < s.span().0))
    }).collect();
    // A shift that goes full circle back to its place is not drawn (the real trades would be their own placebo)
    let short = coins.iter().map(|c| c.0.len() - c.2).min()?.saturating_sub(runs.iter().flat_map(|r| &r.trades).map(|t| t.bars).max()?.max(1)).max(2);
    let mut seed = SEED;
    let mut roll = || { seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15); let z = (seed ^ (seed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9); let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB); 1 + ((z ^ (z >> 31)) % (short as u64 - 1)) as usize };
    let hit = (0..times).filter(|_| {
        let u = roll();
        let total: f64 = coins.iter().zip(runs).flat_map(|((o, s, from), r)| r.trades.iter().map(move |t| {
            let long = t.bars.max(1);
            let i = from + (s.path.t.partition_point(|x| *x < t.entry_t) - from + u) % (o.len() - from - long).max(1);
            t.side as f64 * (o[i + long] / o[i] - 1.0 - (s.acc[i + long] - s.acc[i])) - cost
        })).sum();
        total / n as f64 >= real
    }).count();
    Some((1 + hit) as f64 / (1 + times) as f64)
}

/// Curve → the last value of each day of [a, z] (empty days take the one before, days before the start the first).
pub(crate) fn daily(c: &[(f64, f64)], a: i64, z: i64) -> Vec<f64> { (a..=z).map(|d| c[c.partition_point(|x| x.0 < (d + 1) as f64 * DAY).max(1) - 1].1).collect() }
/// Correlation of the daily returns of two curves. Unknown with fewer than 30 common days or when one side does not move.
pub fn corr(x: &[(f64, f64)], y: &[(f64, f64)], end: f64) -> Option<f64> {
    let day = |t: f64| (t / DAY).floor() as i64;
    let (a, z) = (day(x.first()?.0.max(y.first()?.0)), day(x.last()?.0.min(end - 1.0)));
    let r = |c: &[(f64, f64)]| -> Vec<f64> { daily(c, a, z).windows(2).map(|w| w[1] / w[0] - 1.0).collect() };
    let (x, y) = (r(x), r(y));
    if x.len() < 30 { return None }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let (mx, my) = (mean(&x), mean(&y));
    let (xy, xx, yy) = x.iter().zip(&y).fold((0.0, 0.0, 0.0), |s, (a, b)| (s.0 + (a - mx) * (b - my), s.1 + (a - mx).powi(2), s.2 + (b - my).powi(2)));
    Some(xy / (xx * yy).sqrt()).filter(|c| c.is_finite())
}

/// Trade rows of the settlement → an equity curve per engine. price = day → close of a symbol (None without daily bars).
pub fn ops(rows: &[Value], end: f64, mut price: impl FnMut(&str, &str, &str) -> Res<Option<BTreeMap<i64, f64>>>) -> Res<Vec<Op>> {
    let mut by: BTreeMap<String, Vec<(at_ops::settle::Trade, &Value)>> = BTreeMap::new();
    for r in rows { let t = trade(r)?; by.entry(t.engine.clone()).or_default().push((t, r)) }
    by.into_iter().map(|(name, mut l)| {
        l.sort_by_key(|x| x.0.closed);
        let cap = l[0].1["capital_after"].as_f64().ok_or_else(|| format!("{name}: a trade has no capital_after"))? - l[0].0.pnl;
        let open = l.iter().map(|x| x.0.opened).min().unwrap_or(l[0].0.opened) as f64 / 1e6;      // l is never empty
        let mut now = cap;
        let real: Vec<(f64, f64)> = std::iter::once((open, cap)).chain(l.iter().map(|x| { now += x.0.pnl; (x.0.closed as f64 / 1e6, now) })).collect();
        if !real.iter().all(|x| x.1.is_finite() && x.1 > 0.0) { return Err(format!("{name}: the capital is 0 or less, or not a number")) }
        let mut held: Option<BTreeMap<i64, f64>> = Some(BTreeMap::new());                          // open profit of what is held, day by day
        for (t, r) in &l {
            let m = match &r["metadata"] { Value::String(s) => meta(s)?, Value::Object(m) => m.clone(), _ => return Err(format!("{name}: a trade has no metadata")) };
            let at = r["instrument_id"].as_str().and_then(|s| Some((s.split_once(':')?.0.to_lowercase(), s.rsplit_once('.')?.1.to_lowercase())));
            let side = m.get("side").or(m.get("direction")).and_then(Value::as_str).and_then(|s| match s { "long" => Some(1.0), "short" => Some(-1.0), _ => None });
            let close = match &at { Some((v, k)) => price(v, k, &t.symbol)?, None => None };
            let (Some(add), Some(c), Some(side), Some(p)) = (held.as_mut(), close, side, m.get("entry_price").and_then(Value::as_f64)) else { held = None; break };
            for d in t.opened.div_euclid(DAY as i64 * 1_000_000)..t.closed.div_euclid(DAY as i64 * 1_000_000) {
                if let Some(c) = c.range(..=d).next_back() { *add.entry(d).or_default() += t.size * side * (c.1 / p - 1.0) }
            }
        }
        let mark = held.map(|h| {
            let (a, z) = ((open / DAY).floor() as i64, (end / DAY).floor() as i64);
            daily(&real, a, z).iter().zip(a..).map(|(v, d)| (d as f64 * DAY, v + h.get(&d).unwrap_or(&0.0))).collect()
        });
        Ok(Op { name, real, mark, end })
    }).collect()
}

/// Every axis of one parameter set. venues = (exchange, Calmar over the same period — None if it could not be measured), the first is where it would run. limit = highest correlation allowed with the operating engines. tried = things tried for this idea so far (trials.rs).
pub fn axes(c: &Candidate, set: &Set, syms: &[(String, Sym)], fee: f64, venues: &[(String, Option<f64>)], ops: &[Op], limit: f64, tried: usize, workers: usize) -> Res<Vec<Axis>> {
    let mut out: Vec<Axis> = vec![];
    let sigs: Vec<Signals> = syms.iter().map(|(_, s)| (c.signal)(&s.sig, &set.p)).collect();
    let play = |slip: f64, late: usize| syms.iter().zip(&sigs).map(|((b, s), g)| simulate(s, g, &set.rules, 2.0 * fee + slip, late, s.span().0).map_err(|e| format!("{b}: {e}"))).collect::<Res<Vec<Run>>>();
    let (runs, again) = (play(SLIP[0], 0)?, { let g: Vec<Signals> = syms.iter().map(|(_, s)| (c.signal)(&s.sig, &set.p)).collect(); syms.iter().zip(&g).map(|((_, s), g)| simulate(s, g, &set.rules, 2.0 * fee + SLIP[0], 0, s.span().0)).collect::<Res<Vec<_>>>()? });
    let all = pool(&runs);
    let t = &all.trades;
    let (n, bars) = (t.len(), syms.iter().map(|x| x.1.sig.t.len()).min().unwrap_or(0));
    let enough = n >= MIN_TRADES && bars >= MIN_BARS;
    out.push(Axis { name: "sample", value: format!("trades {n} · bars {bars}"), rule: format!("trades ≥ {MIN_TRADES}, bars ≥ {MIN_BARS}"), from: "tool", ok: Some(enough) });
    // with too small a sample the rest is not measured — the luck of a few trades is not written down as a pass
    let mut put = |name, value: String, rule: &str, from, ok: Option<bool>| out.push(Axis { name, value: if enough { value } else { "not measured, the sample is too small".into() }, rule: rule.into(), from, ok: ok.filter(|_| enough) });

    let end = |r: &[Run]| r.iter().map(|x| x.equity.last().map_or(INIT, |e| e.1)).collect::<Vec<_>>();
    put("repeatable", "twice with the same input".into(), "difference of the final capital < 0.000001", "tool", Some(end(&runs).iter().zip(end(&again)).all(|(a, b)| (a - b).abs() < 1e-6)));
    let hard = play(SLIP[2], 0)?;
    let broke = runs.iter().chain(&hard).zip(syms.iter().chain(syms)).filter(|(r, _)| r.realized.last().is_some_and(|x| x.1 <= 0.0)).map(|x| x.1.0.as_str()).collect::<BTreeSet<_>>();
    put("no ruin", if broke.is_empty() { "none".into() } else { broke.iter().copied().collect::<Vec<_>>().join(" ") }, "the capital of no symbol reaches 0", "added", Some(broke.is_empty()));
    let total = |r: &[Run]| sum(r.iter().flat_map(|x| &x.trades).map(|t| t.ret));
    let pct = |x: f64| format!("{x:+.1}%");
    for (r, name, rule, from) in [(play(SLIP[1], 0)?, "slippage (0.4% round trip)", "sum of trade returns > 0", "tool"), (hard, "slippage (0.3% per side)", "sum of trade returns > 0", "skill")] { let x = total(&r); put(name, format!("{} (normally {})", pct(x), pct(total(&runs))), rule, from, Some(x > 0.0)) }
    let late = stats(&pool(&play(SLIP[0], 1)?)).apr;
    put("entering one bar late", format!("{} a year", pct(late)), "yearly return > 0", "matrix", Some(late > 0.0));

    let (last, stop) = (t.last().map_or(0.0, |x| x.exit_t), syms.iter().map(|x| x.1.span().1).fold(f64::MIN, f64::max));
    for (name, from, at) in [("last two years (from the last exit)", "tool", last), ("last two years (from the end of the data)", "skill", stop)] {
        let v: Vec<f64> = t.iter().filter(|x| x.exit_t >= at - 730.0 * DAY).map(|x| x.ret).collect();
        let x = sum(v.iter().copied());
        put(name, if v.is_empty() { "no trades".into() } else { format!("{} ({} trades, from {})", pct(x), v.len(), date(at - 730.0 * DAY)) }, "sum of returns > 0 (what is held at the end is valued and counted)", from, (!v.is_empty()).then_some(x > 0.0));
    }
    let mut best: Vec<f64> = t.iter().map(|x| x.ret).collect();
    best.sort_by(|a, b| b.total_cmp(a));
    for (name, k, from) in [("concentration (10%, at most 10 trades)", (0.1 * n as f64).round_ties_even().clamp(1.0, 10.0) as usize, "tool"), ("concentration (20 trades)", 20, "skill")] {
        let x = sum(best.iter().skip(k).copied());
        put(name, if n > k { format!("{} (without the best {k}, all {})", pct(x), pct(total(&runs))) } else { "no trades left without them".into() }, "sum of the other returns > 0", from, (n > k).then_some(x > 0.0));
    }
    let lost: Vec<f64> = t.iter().map(|x| x.ret).filter(|x| *x < 0.0).collect();
    let r = if lost.is_empty() { 0.02 } else { -lost.iter().sum::<f64>() / lost.len() as f64 };
    let left = total(&runs) - 100.0 * r * ((0.05 * n as f64) as usize).max(1) as f64;
    put("survivorship", if total(&runs) > 0.0 { format!("{} ({:.0}% more of the trades would have to be delisted to break even)", pct(left), total(&runs) / n as f64 / r) } else { format!("{} (a loss already)", pct(left)) }, "sum > 0 even with an average loss added for 5% of the trades", "tool", Some(left > 0.0));
    let mut year: BTreeMap<String, f64> = BTreeMap::new();
    for x in t { *year.entry(date(x.exit_t)[..4].into()).or_default() += x.ret }
    let won = year.values().filter(|x| **x > 0.0).count();
    put("regime (years)", format!("winning years {won}/{}", year.len()), "years ≥ 3, winning years ≥ 70%", "tool", Some(year.len() >= 3 && won as f64 / year.len() as f64 >= 0.7));

    let (yes, none) = (venues.iter().skip(1).filter(|v| v.1.is_some_and(|x| x > 0.0)).count(), venues.iter().skip(1).filter(|v| v.1.is_none()).count());
    let rest = venues.len().saturating_sub(1);
    let same = match venues.first().and_then(|v| v.1) { _ if rest == 0 => None, None => None, Some(x) if !(x > 0.0) => Some(false), _ if yes * 2 > rest => Some(true), _ if (yes + none) * 2 <= rest => Some(false), _ => None };
    put("exchange consistency", venues.iter().map(|(v, x)| format!("{v} {}", x.map_or("unknown".into(), |x| format!("{x:.2}")))).collect::<Vec<_>>().join(" · ") + if rest == 0 { " · no other exchange to compare with" } else { "" }, "Calmar over the same span: exchange to trade on > 0, most of the others > 0", "skill", same);
    let pnl: Vec<(f64, f64)> = runs.iter().flat_map(|r| r.realized.windows(2).map(|w| (w[1].0, (w[1].1 - w[0].1) / runs.len() as f64))).collect();
    for a in time_axes(&pnl, INIT) { put(a.name, a.value, &a.rule, a.from, a.ok) }

    let near: Vec<(f64, String, bool)> = ops.iter().map(|o| {
        let (r, m) = (corr(&all.realized, &o.real, o.end), o.mark.as_ref().map(|m| corr(&all.equity, m, o.end)));
        let say = |x: Option<f64>| x.map_or("unknown".into(), |x| format!("{x:+.2}"));
        (r.unwrap_or(0.0).abs().max(m.flatten().unwrap_or(0.0).abs()), format!("{} realised {} · valued {}", o.name, say(r), m.map_or("none (no daily bars)".into(), say)), r.is_some() && m != Some(None))      // the 0 of an unknown side is held back by the third field
    }).collect();
    let top = near.iter().max_by(|a, b| a.0.total_cmp(&b.0));
    let ok = match top { None => None, Some(x) if x.0 >= limit => Some(false), _ => near.iter().all(|x| x.2).then_some(true) };
    put("correlation with operation", top.map_or("no settled trades".into(), |x| format!("{:.2} ({}){}", x.0, x.1, near.iter().filter(|x| !x.2).map(|x| format!(" / unknown: {}", x.1)).collect::<String>())), &format!("correlation of daily returns (absolute) < {limit}, realised and valued both"), "tool", ok);
    let many = tried.max(c.sets.len());
    let bar = 0.05 / many as f64;
    let times = PLACEBOS.max((4.0 / bar) as usize);      // with 1000 shifts p never gets below 0.001
    let p = if enough { placebo(syms, &runs, 2.0 * fee + SLIP[0], times) } else { None };
    put("placebo", p.map_or("unknown".into(), |p| format!("p {p:.5} ({times} random shifts, seed {SEED})")), &format!("p < {bar:.5} (0.05 ÷ {many}: parameter sets {}, tried for this idea so far {tried})", c.sets.len()), "registration", p.map(|p| p < bar));

    // the two below are looked at whatever the number of trades
    let ahead: Vec<String> = syms.iter().filter_map(|(b, s)| { let (n, k) = looks_ahead(c.signal, &s.sig, &set.p, workers); k.map(|k| format!("{b} {n} bars (first {})", iso_naive((s.sig.t[k] * 1e6) as i64))) }).collect();
    out.push(Axis { name: "look-ahead", value: if ahead.is_empty() { "the same on every bar".into() } else { ahead.join(" · ") }, rule: "signal with the bars up to there = signal with all bars".into(), from: "tool", ok: Some(ahead.is_empty()) });
    let r = &set.rules;
    let why: Vec<&str> = [(!r.open_first, "a bar that starts beyond the stop line is filled at the stop price (open_first off)"), (r.stop_slip <= 0.0, "the stop has no slippage (stop_slip 0)")].iter().filter(|x| r.stop > 0.0 && x.0).map(|x| x.1).collect();
    // A script with its own fills: trades closed inside a bar were filled exactly on the line (slippage 0)
    let inside: usize = sigs.iter().map(|g| g.inside).sum();
    let why = if inside > 0 { vec!["the script fills right on its line within the bar (slippage 0)"] } else { why };
    let why = if r.take > 0.0 && !r.open_first { [why, vec!["a take-profit reached later in the bar is paid although the exit was due at its open (open_first off)"]].concat() } else { why };
    out.push(Axis { name: "fill assumptions", value: if !why.is_empty() { why.join(" · ") } else if r.stop <= 0.0 { "no stop".into() } else { format!("looks from the open · stop slippage {:.1}%", r.stop_slip * 100.0) }, rule: "the stop is not filled too favourably".into(), from: "added", ok: Some(why.is_empty()) });
    Ok(out)
}

/// Reads the settlement results of every enabled operating strategy. An error when even one is missing or empty — the correlation with a missing strategy is not written as 'low'.
/// Without the folder nothing was ever settled in this copy (a fresh download): no strategy to compare with, and the correlation is unknown.
/// own = the candidate: a strategy file already on paper is not compared with itself.
fn settled(cfg: &Value, data: &Path, dir: &Path, now: f64, own: &str) -> Res<Vec<Op>> {
    if !dir.try_exists().map_err(|e| format!("{}: {e}", dir.display()))? { return Ok(vec![]) }
    let (mut coins, stocks) = strategies(cfg)?;
    coins.retain(|s| *s != own);
    let read = |f: String| -> Res<Value> { let p = dir.join(f); serde_json::from_str(&std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?).map_err(|e| format!("{}: {e}", p.display())) };
    let (mut out, mut seen): (Vec<Op>, BTreeMap<String, Option<BTreeMap<i64, f64>>>) = (vec![], BTreeMap::new());
    for s in coins {
        let d = read(format!("{s}.json"))?;
        let rows = d["trades"].as_array().filter(|r| !r.is_empty()).ok_or_else(|| format!("{s}: no settled trades"))?;
        let end = parse_iso(d["end"].as_str().ok_or_else(|| format!("{s}: no time at which the settlement ended"))?)? as f64 / 1e6;
        out.extend(ops(rows, end, |v, m, b| {
            let k = format!("{v}/{m}/{b}");
            if !seen.contains_key(&k) {
                let c = match load(data, (v, m, b), "1d", "", now) { Ok(s) => Some(s.sig.t.iter().zip(&s.sig.c).map(|x| ((x.0 / DAY) as i64, *x.1)).collect()), Err(No::Bad(e)) => return Err(e), Err(No::Missing(_) | No::NotFor(_)) => None };      // a symbol without daily bars = compared only on realized profit, and written so
                seen.insert(k.clone(), c);
            }
            Ok(seen[&k].clone())
        })?);
    }
    for s in stocks {
        let c = read(format!("eq_{s}.json"))?["equity_curve"].as_array().ok_or_else(|| format!("{s}: no equity curve"))?.iter().map(|p| Ok((days(p[0].as_str().unwrap_or(""))? as f64 * DAY, p[1].as_f64().filter(|x| *x > 0.0).ok_or_else(|| format!("{s}: odd capital {p}"))?))).collect::<Res<Vec<(f64, f64)>>>()?;
        let end = c.last().ok_or_else(|| format!("{s}: the equity curve is empty"))?.0 + DAY;
        out.push(Op { name: s.into(), real: c.clone(), mark: Some(c), end });
    }
    Ok(out)
}

/// Most bars the screen gets for one symbol.
const SHOWN: usize = 20_000;
/// What the screen draws: the bars the rule saw and the trades counted in the verdict, per symbol. s = `seen`, so nothing of the closed last year is in it.
// shortcut: only the newest SHOWN bars (two years of hours, 55 of days). Group the bars when older trades have to be looked at too.
fn drawn(c: &Candidate, set: &Set, seen: &[(String, Sym)], cost: f64) -> Res<serde_json::Value> {
    Ok(seen.iter().map(|(name, s)| {
        let (b, r) = (&s.sig, simulate(s, &(c.signal)(&s.sig, &set.p), &set.rules, cost, 0, s.span().0).map_err(|e| format!("{name}: {e}"))?);
        let bars: Vec<[f64; 5]> = (b.t.len().saturating_sub(SHOWN)..b.t.len()).map(|i| [b.t[i], b.o[i], b.h[i], b.l[i], b.c[i]]).collect();
        if !bars.iter().flatten().chain(r.trades.iter().flat_map(|t| [&t.entry_t, &t.exit_t, &t.entry, &t.exit, &t.ret])).all(|x| x.is_finite()) { return Err(format!("{name}: a bar or a trade is not a number")) }
        Ok(serde_json::json!({"symbol": name, "bars": bars, "trades": r.trades.iter().map(|t| serde_json::json!({"side": t.side, "opened": t.entry_t, "closed": t.exit_t, "entry": t.entry, "exit": t.exit, "pct": t.ret * 100.0, "reason": t.reason})).collect::<Vec<_>>()}))
    }).collect::<Res<Vec<_>>>()?.into())
}
/// Writes a file for the screen and reads it back.
fn put(f: &Path, text: &str) -> Res<()> {
    let dir = f.parent().ok_or("no folder to write to")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    at_ops::replace(f, text)?;
    if std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))? != text { return Err(format!("{}: what was written and what was read differ", f.display())) }
    Ok(())
}

/// Judges one parameter set, writes it to out and reads it back → (verdict, last line). The first of a.venues = the exchange where it would run.
pub fn run(a: &Ask, settle: &Path, out: &Path, book: &Book) -> Res<(&'static str, String)> {
    let c = find(&a.name).ok_or_else(|| format!("{}: not a candidate (at-lab list) — the replay of an operating strategy is the settlement's work{}", a.name, crate::plugins::refused(&a.name)))?;
    let ([market], [target], [tf]) = (&a.markets[..], &a.targets[..], &a.tfs[..]) else { return Err("a verdict takes one cell — only one of --markets, --targets, --tfs (a + within --targets is fine)".into()) };
    if let Some(w) = c.not_for(market, tf) { return Err(format!("{}: {w}", a.name)) }
    let fit: Vec<&Set> = c.sets.iter().filter(|s| (s.tf.is_empty() || s.tf == tf) && (a.sets.is_empty() || a.sets.iter().any(|x| x == s.name))).collect();
    let [set] = fit[..] else { return Err(format!("pick exactly one parameter set (--sets) — {} fit: {}", fit.len(), fit.iter().map(|s| s.name).collect::<Vec<_>>().join(" "))) };
    let (cut, key) = (trials::cut(a.now), trials::key(c, set, market, target, tf)?);
    let ask = Ask { name: a.name.clone(), root: a.root.clone(), data: a.data.clone(), venues: a.venues.clone(), markets: a.markets.clone(), targets: a.targets.clone(), tfs: a.tfs.clone(), sets: vec![set.name.into()], start: None, end: Some(cut), common: true, min_trades: MIN_TRADES, workers: a.workers, now: a.now };
    let rows = matrix::run(&ask)?;
    if rows.len() != a.venues.len() { return Err(format!("{} exchanges but {} cells", a.venues.len(), rows.len())) }
    // An exchange with too few trades does not count as one that was measured
    let venues: Vec<(String, Option<f64>)> = rows.iter().map(|r| (r.at[0].clone(), r.scores.last().filter(|s| r.state == State::Ran && s.trades.len() >= MIN_TRADES).map(|s| s.calmar))).collect();
    let syms = target.split('+').map(|b| load(&a.data, (&a.venues[0], market, b), tf, set.rules.path, a.now).map(|s| (b.to_string(), s)).map_err(|e| format!("{b}: {e:?}"))).collect::<Res<Vec<_>>>()?;
    let cfg = at_runtime::yaml::config(&a.root.join("config.yaml"))?;
    let ops = settled(&cfg, &a.data, settle, a.now, &a.name)?;
    let limit = cfg["auto_promote"]["corr_threshold"].as_f64().filter(|x| *x > 0.0 && *x <= 1.0).ok_or("config auto_promote.corr_threshold is missing or not within 0~1")?;
    let seen: Vec<(String, Sym)> = syms.iter().map(|(b, s)| (b.clone(), s.until(cut))).collect();
    if let Some((b, s)) = seen.iter().find(|x| x.1.path.t.len() < 2) { return Err(format!("{b}: only {} bars before {} — the last year is kept for the end", s.path.t.len(), date(cut))) }
    let tried = book.tried(&a.name, &[(key.clone(), format!("{} {market} {target} {tf}", set.name))], a.now)?;
    let fee = fee(&a.venues[0], market);
    let mut l = axes(c, set, &seen, fee, &venues, &ops, limit, tried, a.workers)?;
    let mut notes = crate::overfit::notes(c, set, tf, &seen, 2.0 * fee + SLIP[0], tried)?;
    if let Some(n) = crate::plugins::never(&a.name, &seen) {
        let n = n.unwrap_or_else(|e| vec![format!("unknown: {e}")]);
        notes.push(crate::overfit::Note { name: "conditions that were never true", value: if n.is_empty() { "none".into() } else { n.join(" · ") }, rule: "how often each condition of the file was true on the bars judged here; one that never is keeps the rule from trading, or does nothing" });
    }
    l.extend(crate::plugins::axis(&a.name, &cfg[&a.name], &syms));
    let sound = l.iter().all(|a| ["pass", "caution"].contains(&word(a)));
    let (value, ok) = book.last_year(&a.name, &key, a.now, sound, &|from| trials::since(c, set, &syms, 2.0 * fee + SLIP[1], from))?;
    l.push(Axis { name: "the closed last year", value, rule: "sum of trade returns > 0 at 0.4% round trip, opened once per idea".into(), from: "the user, 2026-12-31", ok });
    let v = verdict(&l);
    let list = |w: &str| l.iter().filter(|a| word(a) == w).map(|a| a.name).collect::<Vec<_>>().join(", ");
    let end = format!("verdict: {v} · fail [{}] · unknown [{}] · caution [{}]", list("fail"), list("unknown"), list("caution"));
    let mut md = vec![format!("# Promotion verdict {} {} — {} {}/{}/{}", a.name, set.name, target, a.venues[0], market, tf), String::new(), "| axis | value | condition to pass | written in | result |".into(), "|---|---|---|---|---|".into()];
    md.extend(l.iter().map(|a| format!("| {} | {} | {} | {} | {} |", a.name, a.value, a.rule, a.from, word(a))));
    md.extend([String::new(), end.clone(), String::new(), "For reading only, no part of the verdict:".into()]);
    md.extend(notes.iter().map(|n| format!("- {}: {} — {}", n.name, n.value, n.rule)));
    md.extend([String::new(), format!("- Everything but the last row was measured on data up to {}. Neither the matrix nor this verdict shows a result from the year after it.", date(cut)), "- It passes only when every axis passes. Unknown is no pass. Caution = only the concentration (20 trades) is missed — a person looks and decides.".into(),
        "- Not measured here: that the live input is the same (skill ⑦ — after moving it to the operating engine), the assumption that a take-profit fills as soon as it is touched. Registration and sizing are decided by a person.".into(), String::new(), "## Data".into(), String::new()]);
    md.extend(syms.iter().map(|(_, s)| format!("- {}", s.print)));
    md.push(format!("- settlement {} (up to {})", settle.display(), ops.iter().map(|o| o.end).min_by(f64::total_cmp).map_or("none — ".into(), |t| date(t - 1.0))));
    let text = md.join("\n") + "\n" + &crate::plugins::mark(&a.name, &at_ops::settle::today(a.now));
    let cell = format!("{}_{market}_{target}_{tf}_{}", a.venues[0], set.name);
    let f = out.join(format!("judge_{cell}.md"));
    put(&f, &text)?;
    // the trades first: a verdict that says it has them always does
    let trades = drawn(c, set, &seen, 2.0 * fee + SLIP[0])?;
    put(&book.web.join("trades").join(format!("{}.{cell}.json", a.name)), &trades.to_string())?;
    let show = serde_json::json!({"name": a.name, "what": c.what, "set": set.name, "venue": a.venues[0], "market": market, "target": target, "tf": tf, "day": at_ops::settle::today(a.now), "verdict": v, "seen_to": date(cut), "tried": tried, "trades": true,
        "notes": notes.iter().map(|n| serde_json::json!({"name": n.name, "value": n.value, "rule": n.rule})).collect::<Vec<_>>(),
        "axes": l.iter().map(|a| serde_json::json!({"name": a.name, "value": a.value, "rule": a.rule, "result": word(a)})).collect::<Vec<_>>()}).to_string();
    put(&book.web.join(format!("{}.{cell}.json", a.name)), &show)?;
    print!("{text}");
    Ok((v, format!("{end} → {}", f.display())))
}
