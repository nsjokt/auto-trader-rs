//! Simulated fills and metrics — simulate and finalize of the old Python (archive branch, scripts/candidate_bt/_common.py). With the rule fields at their defaults the numbers are the same.
//! A signal comes from finished bars; entry, exit by condition and time stop fill at the next open, only stop and take-profit inside a bar. All capital is compounded, so it measures the strength of the signal, not a trade size.
use crate::data::{Bars, Sym};
use crate::Res;
pub use at_pine::play::Fill;

pub const INIT: f64 = 1000.0;
const YEAR: f64 = 365.25 * 86400.0;

/// Exit rules. 0, "" and false = not used (as in the original). Ratios: 0.05 = 5 %.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    /// Time stop: how many fill bars after the entry.
    pub hold: usize,
    pub stop: f64,
    pub take: f64,
    /// Fills are looked at on bars of this interval ("" = the signal bars).
    pub path: &'static str,
    /// Looks at the open of a bar first: time stop and exit by condition come before that bar's stop, and a bar that opens past the stop line fills at its open.
    pub open_first: bool,
    /// How much further a stop fill slips.
    pub stop_slip: f64,
    /// Only signals with data up to their time stop (even when one bar late).
    pub whole: bool,
    /// After a stop it does not enter again until the original time stop. It may enter right at the open of that time.
    pub lock: bool,
}
pub const PLAIN: Rules = Rules { hold: 0, stop: 0.0, take: 0.0, path: "", open_first: false, stop_slip: 0.0, whole: false, lock: false };

/// Per signal bar: dir = at the next open after it ends, +1 buys · −1 sells · 0. exit = closes at the next open (empty = no exit by condition).
/// What decides its own fills, such as a converted Pine script, writes its trades straight into fills (dir and exit stay empty). stop = why no signal could be made.
#[derive(Clone, Debug, Default)]
pub struct Signals { pub dir: Vec<i8>, pub exit: Vec<bool>, pub fills: Option<Vec<Fill>>, pub stop: String, /** number of trades closed on a line inside a bar */ pub inside: usize,
    /** exits of a short (empty = exit counts for both sides) */ pub exit_short: Vec<bool>,
    /** stop price of a trade entered on this bar's signal; it stays where it is. Without a number the bar enters nothing (empty = no such line) */ pub line: Vec<f64> }
/// ret = return after costs and funding, mae = worst move against it while held (negative), bars = number of fill bars held.
#[derive(Clone, Debug, PartialEq)]
pub struct Trade { pub side: i8, pub entry_t: f64, pub exit_t: f64, pub entry: f64, pub exit: f64, pub reason: &'static str, pub ret: f64, pub bars: usize, pub mae: f64 }
/// equity = value at every bar while holding + exits, realized = exits only. (seconds, capital) ends[k] = how many points of equity there are once trade k is closed (empty for several symbols together).
#[derive(Clone, Debug)]
pub struct Run { pub trades: Vec<Trade>, pub equity: Vec<(f64, f64)>, pub realized: Vec<(f64, f64)>, pub ends: Vec<usize>, pub years: f64, pub exposure: f64 }
#[derive(Clone, Debug, PartialEq)]
pub struct Stats { pub apr: f64, pub total: f64, pub mdd_realized: f64, pub mdd_mtm: f64, pub calmar: f64, pub sharpe: f64, pub sortino: f64, pub win: f64, pub trades: usize, pub avg: f64, pub exposure: f64 }

/// One trade entered at the open of fill bar e: (entry index, exit index, exit price, reason, worst move against it). None when it cannot enter. through = how far the price must go beyond the take-profit before it fills (0 = touched is enough).
pub fn one(b: &Bars, out: &[bool], e: usize, side: i8, r: &Rules, through: f64, line: Option<f64>) -> Option<(usize, usize, f64, &'static str, f64)> {
    let (n, d) = (b.t.len(), side as f64);
    let i = (e..n).find(|i| !b.o[*i].is_nan())?;                                  // if the exchange was closed then, the first open after it
    let (p, due) = (b.o[i], if r.hold > 0 { e + r.hold } else { usize::MAX });
    if due <= i { return None }
    let (sl, tp) = (line.unwrap_or(p * (1.0 - d * r.stop)), p * (1.0 + d * r.take));
    if line.is_some_and(|x| !(d * (p - x) > 0.0)) { return None }                 // no line, or the price opens beyond it: nothing to enter
    let past = |x: f64, line: f64, up: bool| if up { x >= line } else { x <= line };
    let slip = |x: f64| x * (1.0 - d * r.stop_slip);
    let (mut mae, mut called, mut last) = (0.0f64, false, i);
    for j in i..n {
        called |= j > i && out.get(j) == Some(&true);
        if b.o[j].is_nan() { continue }
        let at_open = if j >= due { Some("time_stop") } else if called { Some("signal_exit") } else { None };
        let back = |mae: f64, x: f64| mae.min(d * (x / p - 1.0));
        if let (true, Some(why)) = (r.open_first, at_open) { return Some((i, j, b.o[j], why, back(mae, b.o[j]))) }
        let (worst, best) = if side > 0 { (b.l[j], b.h[j]) } else { (b.h[j], b.l[j]) };
        if (r.stop > 0.0 || line.is_some()) && past(worst, sl, side < 0) {                            // if take-profit was touched in the same bar too, it counts as a stop (the order is unknown)
            let x = slip(if r.open_first && past(b.o[j], sl, side < 0) { b.o[j] } else { sl });
            return Some((i, j, x, "disaster_sl", back(back(mae, worst), x)));
        }
        if r.take > 0.0 && past(best, tp * (1.0 + d * through), side > 0) { return Some((i, j, tp, "take_profit", back(mae, worst))) }
        if let Some(why) = at_open { return Some((i, j, b.o[j], why, back(mae, b.o[j]))) }
        mae = back(mae, worst);
        last = j;
    }
    (!r.whole).then(|| (i, last, b.c[last], "eod", mae))
}

struct Placed { dir: Vec<i8>, long: Vec<bool>, short: Vec<bool>, line: Vec<f64> }
/// Signals → what happens per fill bar. late = how many signal bars late.
fn place(s: &Sym, g: &Signals, late: usize) -> Res<Placed> {
    let n = s.path.t.len();
    if g.dir.len() != s.sig.t.len() || !(g.exit.is_empty() || g.exit.len() == g.dir.len()) { return Err(format!("signals {} and exits {} differ from the {} bars", g.dir.len(), g.exit.len(), s.sig.t.len())) }
    if [g.exit_short.len(), g.line.len()].iter().any(|k| ![0, g.dir.len()].contains(k)) { return Err(format!("exits of shorts {} and stop lines {} differ from the {} bars", g.exit_short.len(), g.line.len(), g.dir.len())) }
    let bars = |k: usize| if k == 0 { 0 } else { n };
    let mut x = Placed { dir: vec![0; n], long: vec![false; bars(g.exit.len())], short: vec![false; bars(g.exit_short.len())], line: vec![f64::NAN; bars(g.line.len())] };
    for (k, next) in s.next.iter().enumerate() {
        let at = next + late * s.per;
        if at >= n { continue }
        if !(-1..=1).contains(&g.dir[k]) { return Err(format!("a signal must be -1, 0 or 1 ({})", g.dir[k])) }
        x.dir[at] = g.dir[k];
        if let Some(o) = g.exit.get(k) { x.long[at] = *o }
        if let Some(o) = g.exit_short.get(k) { x.short[at] = *o }
        if let Some(l) = g.line.get(k) { x.line[at] = *l }
    }
    if g.exit_short.is_empty() { x.short = x.long.clone() }
    Ok(x)
}

/// One symbol, one trade after another without overlap. cost = round-trip cost ratio, start = enters from this time (s) on.
pub fn simulate(s: &Sym, g: &Signals, r: &Rules, cost: f64, late: usize, start: f64) -> Res<Run> { simulate_through(s, g, r, cost, late, start, 0.0) }
/// The same with a take-profit that fills only after the price went `through` beyond it. No field of `Rules`: those are part of the key in the book of tries, and a new one would forget every try so far.
pub fn simulate_through(s: &Sym, g: &Signals, r: &Rules, cost: f64, late: usize, start: f64, through: f64) -> Res<Run> {
    if !(cost > 0.0 && cost < 1.0) { return Err(format!("the cost must be above 0 ({cost})")) }
    if !g.stop.is_empty() { return Err(g.stop.clone()) }
    if r.lock && r.hold == 0 { return Err("lock waits for the time stop, and there is none (hold 0)".into()) }
    let (b, n) = (&s.path, s.path.t.len());
    let from = b.t.partition_point(|t| *t < start);
    if n - from < 2 { return Err(format!("only {} bars after the start", n - from)) }
    let mut cap = INIT;
    let mut run = Run { trades: vec![], equity: vec![(b.t[from], cap)], realized: vec![(b.t[from], cap)], ends: vec![], years: ((b.t[n - 1] - b.t[from]) / YEAR).max(1e-6), exposure: 0.0 };
    let mut held = 0usize;
    // One trade into the book: (side, entry index, entry price) → (exit index, exit price, reason, worst move against it). Returns the capital left.
    let mut book = |run: &mut Run, cap: f64, (side, i, p): (i8, usize, f64), (j, x, reason, mae): (usize, f64, &'static str, f64)| {
        let d = side as f64;
        let net = |x: f64, k: usize| d * (x / p - 1.0) - d * (s.acc[k] - s.acc[i]) - cost;
        let marks = if reason == "eod" { i..j + 1 } else { i..j };
        for k in marks.filter(|k| !b.c[*k].is_nan()) { run.equity.push((b.t[k], (cap * (1.0 + net(b.c[k], k))).max(0.0))); held += 1 }
        // Funding settled within the bar of the exit. Held to its end = all of it. Closed on a line inside = at an unknown time: what would be paid is paid, what would be received is not
        // shortcut: not with the optimistic old rules (open_first off: judge refuses those with a stop or a take-profit) and not on bars shorter than 8 hours (one settlement at most, at the very start), so that both stay equal to the old Python tool trade by trade
        let extra = if (r.open_first || g.fills.is_some()) && b.tf >= 8.0 * 3600.0 { d * s.within[j] } else { 0.0 };
        let extra = match reason { "eod" => extra, "time_stop" | "signal_exit" => 0.0, "script" if x == b.o[j] => 0.0, _ => extra.max(0.0) };
        let gone = r.stop == 0.0 && g.line.is_empty() && mae <= -1.0;                                  // a short without a stop whose price doubles = liquidated on the spot (coming back earns nothing)
        let (ret, reason) = if gone { (-1.0, "liquidated") } else { (net(x, j) - extra, reason) };
        let cap = (cap * (1.0 + ret)).max(0.0);
        run.trades.push(Trade { side, entry_t: b.t[i], exit_t: b.t[j], entry: p, exit: x, reason, ret, bars: j - i, mae });
        run.equity.push((b.t[j], cap));
        run.ends.push(run.equity.len());
        run.realized.push((b.t[j], cap));
        cap
    };
    if let Some(f) = &g.fills {
        if !r.path.is_empty() || r.hold > 0 || r.stop > 0.0 || r.take > 0.0 || !g.dir.is_empty() || !g.exit.is_empty() || !g.exit_short.is_empty() || !g.line.is_empty() { return Err("no exit rules are put on top of a signal that fills by itself".into()) }
        let mut free = 0;
        for f in f {
            if f.entry.0 < free || f.exit.is_some_and(|x| x.0 < f.entry.0) || f.side.abs() != 1 || !(f.entry.1 > 0.0) { return Err(format!("trades overlap or are reversed: {f:?}")) }
            free = f.exit.map_or(n, |x| x.0);
            let i = f.entry.0 + late;
            if i >= n || b.t[i] < start { continue }
            // The late one trades at the open one bar later
            let p = if late == 0 { f.entry.1 } else { b.o[i] };
            // A stock halted that day has no open: the script would be filled where nobody could trade
            if let Some(k) = [Some(i), f.exit.map(|x| x.0 + late).filter(|j| *j < n)].into_iter().flatten().find(|k| b.o[*k].is_nan()) { return Err(format!("the script fills on {}, when trading was halted", at_engines::spec::iso_day((b.t[k] / 86400.0) as i64))) }
            let (j, x, why) = match f.exit { Some((j, x)) if j + late < n => (j + late, if late == 0 { x } else { b.o[j + late] }, "script"), _ => (n - 1, b.c[n - 1], "eod") };
            let d = f.side as f64;
            let mae = (i..j).map(|k| if d > 0.0 { b.l[k] } else { b.h[k] }).chain([x]).map(|x| d * (x / p - 1.0)).fold(0.0, f64::min);
            cap = book(&mut run, cap, (f.side, i, p), (j, x, why, mae));
            if cap <= 0.0 { break }
        }
        run.exposure = held as f64 / (n - from) as f64;
        return Ok(run);
    }
    let Placed { dir, long: out, short: out_short, line } = place(s, g, late)?;
    let mut e = from;
    while e < n {
        let short = r.whole && e + s.per * (1 - late.min(1)) + r.hold >= n;      // so that it uses the same signals as the one a bar late — the one on time also asks for one more bar
        let Some((i, j, x, reason, mae)) = (dir[e] != 0 && !short).then(|| one(b, if dir[e] > 0 { &out } else { &out_short }, e, dir[e], r, through, line.get(e).copied())).flatten() else { e += 1; continue };
        cap = book(&mut run, cap, (dir[e], i, b.o[i]), (j, x, reason, mae));
        if cap == 0.0 { break }                                                  // bankrupt — going on with negative capital would turn the next big loss into a profit
        e = if r.lock { e + r.hold.max(1) } else { j + 1 };
    }
    run.exposure = held as f64 / (n - from) as f64;
    Ok(run)
}

/// Adds up symbols run separately with equal money. With one it stays as it is.
pub fn pool(runs: &[Run]) -> Run {
    if let [one] = runs { return one.clone() }
    let sum = |f: fn(&Run) -> &Vec<(f64, f64)>| {
        let mut at: Vec<f64> = runs.iter().flat_map(|r| f(r).iter().map(|x| x.0)).collect();
        at.sort_by(f64::total_cmp);
        at.dedup();
        let mut pos: Vec<(usize, f64)> = vec![(0, INIT); runs.len()];
        at.into_iter().map(|t| {
            for (p, r) in pos.iter_mut().zip(runs) { while f(r).get(p.0).is_some_and(|x| x.0 <= t) { *p = (p.0 + 1, f(r)[p.0].1) } }
            (t, pos.iter().map(|p| p.1).sum::<f64>() / runs.len() as f64)
        }).collect::<Vec<_>>()
    };
    let (equity, realized) = (sum(|r| &r.equity), sum(|r| &r.realized));
    let mut trades: Vec<Trade> = runs.iter().flat_map(|r| r.trades.clone()).collect();
    trades.sort_by(|a, b| a.exit_t.total_cmp(&b.exit_t));
    Run { trades, equity, realized, ends: vec![], years: runs.iter().map(|r| r.years).fold(0.0, f64::max), exposure: runs.iter().map(|r| r.exposure).sum::<f64>() / runs.len() as f64 }
}

/// The same trades out of one capital: each takes weight(symbol, time) of what the whole account is worth when it opens, never more than is free (nothing is borrowed). Every run must come from `simulate`.
pub fn shared(runs: &[Run], weight: impl Fn(usize, f64) -> f64) -> Run {
    struct Leg { k: usize, money: f64, worth: f64, at: usize }
    let mut times: Vec<f64> = runs.iter().flat_map(|r| r.equity.iter().map(|x| x.0)).collect();
    times.sort_by(f64::total_cmp);
    times.dedup();
    let (mut cash, mut open, mut next) = (INIT, runs.iter().map(|_| None).collect::<Vec<Option<Leg>>>(), vec![0; runs.len()]);
    let mut out = Run { trades: vec![], equity: vec![], realized: vec![], ends: vec![], years: runs.iter().map(|r| r.years).fold(0.0, f64::max), exposure: 0.0 };
    for (at, t) in times.iter().copied().enumerate() {
        let mut paid = out.realized.is_empty();
        for (o, r) in open.iter_mut().zip(runs) { if let Some(l) = o.take_if(|l| r.trades[l.k].exit_t <= t) { cash += l.money * r.trades[l.k].ret; paid = true } }
        let gain = |open: &[Option<Leg>]| open.iter().flatten().map(|l| l.money * (l.worth - 1.0)).sum::<f64>();
        let all = cash + gain(&open);                                             // before any of this moment's entries, so that their order does not matter
        for (i, r) in runs.iter().enumerate() {
            while let Some(x) = r.trades.get(next[i]).filter(|x| x.entry_t <= t) {
                let k = next[i];
                next[i] += 1;
                let free = cash - open.iter().flatten().map(|l| l.money).sum::<f64>();
                let money = (weight(i, t) * all).min(free).max(0.0);
                if money == 0.0 { continue }
                out.trades.push(x.clone());
                if x.exit_t <= t { cash += money * x.ret; paid = true } else { open[i] = Some(Leg { k, money, worth: 1.0, at: if k == 0 { 1 } else { r.ends[k - 1] } }) }
            }
        }
        for (o, r) in open.iter_mut().zip(runs) {
            let Some(l) = o else { continue };
            let base = r.equity[if l.k == 0 { 0 } else { r.ends[l.k - 1] - 1 }].1;
            while l.at < r.ends[l.k] && r.equity[l.at].0 <= t { (l.worth, l.at) = (r.equity[l.at].1 / base, l.at + 1) }
        }
        let now = cash + gain(&open);
        out.equity.push((t, now));
        if paid { out.realized.push((t, cash)) }
        // there are points only while something is held, so each counts for the time up to the next
        if let (true, Some(next)) = (now > 0.0, times.get(at + 1)) { out.exposure += open.iter().flatten().map(|l| l.money * l.worth).sum::<f64>() / now * (next - t) }
    }
    out.exposure /= out.years * YEAR;
    out
}
/// Shares for `shared` that let every symbol swing the account about equally: 1 ÷ the spread of its last 60 bar returns finished before the entry, as a part of all symbols. One with too short a history gets nothing yet.
pub fn calm<'a>(syms: &'a [&'a Sym]) -> impl Fn(usize, f64) -> f64 + 'a {
    const N: usize = 60;
    let inverse = |s: &Sym, t: f64| {
        let n = s.sig.t.partition_point(|x| x + s.sig.tf <= t);
        if n <= N { return 0.0 }
        let r: Vec<f64> = s.sig.c[n - N - 1..n].windows(2).map(|w| w[1] / w[0] - 1.0).collect();
        let mean = r.iter().sum::<f64>() / N as f64;
        let sd = (r.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (N - 1) as f64).sqrt();
        if sd > 0.0 { 1.0 / sd } else { 0.0 }
    };
    move |i, t| { let all: Vec<f64> = syms.iter().map(|s| inverse(s, t)).collect(); if all[i] > 0.0 { all[i] / all.iter().sum::<f64>() } else { 0.0 } }
}

fn drawdown(v: &[(f64, f64)]) -> f64 {
    let (mut top, mut low) = (f64::MIN, 0.0f64);
    for x in v { top = top.max(x.1); if top > 0.0 { low = low.min((x.1 - top) / top) } }
    low
}
/// (Sharpe, Sortino). 0 with too few points or no movement.
fn ratios(v: &[(f64, f64)], years: f64) -> (f64, f64) {
    let r: Vec<f64> = v.windows(2).filter(|w| w[0].1 > 0.0).map(|w| w[1].1 / w[0].1 - 1.0).collect();
    if v.len() < 3 || r.len() < 2 { return (0.0, 0.0) }
    let n = r.len() as f64;
    let mean = r.iter().sum::<f64>() / n;
    let (sd, down) = ((r.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt(), (r.iter().filter(|x| **x < 0.0).map(|x| x * x).sum::<f64>() / n).sqrt());
    let per = |x: f64| if x < 1e-12 { 0.0 } else { mean / x * (n / years).sqrt() };
    (per(sd), per(down))
}
/// Metrics. Ratios are % (win rate and mean too), exposure 0–1.
pub fn stats(r: &Run) -> Stats {
    let end = r.equity.last().map_or(INIT, |x| x.1);
    let n = r.trades.len();
    let apr = if end > 0.0 { ((end / INIT).powf(1.0 / r.years) - 1.0) * 100.0 } else { -100.0 };
    let (mdd_mtm, (sharpe, sortino)) = (drawdown(&r.equity) * 100.0, ratios(&r.equity, r.years));
    let share = |x: f64| if n > 0 { 100.0 * x / n as f64 } else { 0.0 };
    Stats { apr, total: (end / INIT - 1.0) * 100.0, mdd_realized: drawdown(&r.realized) * 100.0, mdd_mtm, calmar: if mdd_mtm.abs() > 1e-9 { apr / mdd_mtm.abs() } else { 0.0 }, sharpe, sortino,
            win: share(r.trades.iter().filter(|t| t.ret > 0.0).count() as f64), trades: n, avg: share(r.trades.iter().map(|t| t.ret).sum()), exposure: r.exposure }
}
