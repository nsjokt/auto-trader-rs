#![cfg(private)]
//! The last part of the archived rules against their Python originals, run on the fixed copy m89_20261221 (expected values: tests/golden/m112).
//! Three ways to compare: signals and exits added up per coin and rule · every trade the original made by itself, entered where it entered · for the bundle, which coins were chosen when, and how long a pair was held.
use at_lab::candidates::find;
use at_lab::data::{build, load, Bars, Sym};
use at_lab::sim;
use at_ops::text::csv;
use at_runtime::data::read_cols;
use std::collections::BTreeMap;
use std::path::PathBuf;

const NOW: f64 = 1_798_300_000.0;                        // 2026-12-26 — every bar of the copy ended before it
const COST: f64 = 0.0012;
fn root() -> PathBuf { PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")) }
fn data() -> PathBuf { root().join("data/snapshots/m89_20261221") }
/// The bars of the copy, with what Binance answered about the missing ones beside them.
fn asked() -> PathBuf {
    static DIR: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
        let d = std::env::temp_dir().join(format!("at-lab-moved-d-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();      // nothing left over = nothing to remove
        std::fs::create_dir_all(&d).unwrap();
        for x in ["ohlcv", "futures"] { std::os::unix::fs::symlink(data().join(x), d.join(x)).unwrap() }
        std::fs::copy(root().join("tests/golden/m104/holes.json"), d.join("holes.json")).unwrap();
        d
    });
    DIR.clone()
}
fn coin(c: &str, tf: &str) -> Sym { load(&asked(), ("binance", "spot", c), tf, "", NOW).unwrap() }
/// Daily bars of an ETF from the same copy, as they are.
fn etf(name: &str) -> Sym {
    let mut c = read_cols(&data().join(format!("{name}.parquet")), &["open_time", "open", "high", "low", "close", "volume"]).unwrap().into_iter();
    let t = c.next().unwrap().i().unwrap().into_iter().map(|x| x as f64 / 1e9).collect();
    let mut f = || c.next().unwrap().f().unwrap();
    build(Bars { tf: 86400.0, t, o: f(), h: f(), l: f(), c: f(), v: f(), ..Default::default() }, 86400.0, false, &[], name.into()).unwrap()
}
fn rows(file: &str) -> Vec<BTreeMap<String, String>> {
    let mut t = csv(&std::fs::read_to_string(root().join("tests/golden/m112").join(file)).unwrap()).into_iter();
    let head = t.next().unwrap();
    let l: Vec<_> = t.map(|r| { assert_eq!(r.len(), head.len(), "{file}: {r:?}"); head.iter().cloned().zip(r).collect() }).collect();
    assert!(!l.is_empty(), "{file} has no lines");
    l
}
fn near(a: f64, b: &str) -> bool { let b: f64 = b.parse().unwrap(); (a - b).abs() <= 1e-9 * b.abs().max(1.0) }

/// Signals compared. Every set of the candidate must be in the file and must have signalled.
fn says(id: &str) -> usize {
    let c = find(id).unwrap();
    let (mut bars, mut seen): (BTreeMap<(String, &str), Sym>, BTreeMap<&str, usize>) = (BTreeMap::new(), BTreeMap::new());
    for w in rows(&format!("{id}.csv")) {
        let at = format!("{id} {} {}", w["coin"], w["rule"]);
        let set = c.sets.iter().find(|s| s.name == w["rule"]).unwrap_or_else(|| panic!("{at}: no such set"));
        let s = bars.entry((w["coin"].clone(), set.tf)).or_insert_with(|| coin(&w["coin"], set.tf));
        let g = (c.signal)(&s.sig, &set.p);
        assert!(g.stop.is_empty() && g.line.is_empty(), "{at}: {}", g.stop);
        let all = |x: &[bool]| { let l: Vec<usize> = (0..x.len()).filter(|k| x[*k]).collect(); [l.len(), l.iter().sum()] };
        let acts: Vec<usize> = (0..g.dir.len()).filter(|k| g.dir[*k] != 0).collect();
        let side = |d: i8| acts.iter().filter(|k| g.dir[**k] == d).count();
        let ([a, sa], [b, sb]) = (all(&g.exit), all(if g.exit_short.is_empty() { &g.exit } else { &g.exit_short }));
        let got = [g.dir.len(), side(1), side(-1), acts.iter().map(|k| s.sig.t[*k] as usize).sum(), a, b, sa, sb];
        assert_eq!(got.map(|x| x.to_string()), ["bars", "longs", "shorts", "sum_t", "exits_long", "exits_short", "sum_exit_long", "sum_exit_short"].map(|k| w[k].clone()), "{at}");
        *seen.entry(set.name).or_default() += acts.len();
        if w["trades"].is_empty() { continue }
        let r = sim::simulate(s, &g, &set.rules, COST, 0, s.span().0).unwrap().trades;
        let done: Vec<_> = r.iter().filter(|t| t.reason != "eod").collect();                       // the original notes a trade when it is over
        let sum = |f: fn(&sim::Trade) -> f64| done.iter().map(|t| f(t)).sum::<f64>();
        assert_eq!([done.len().to_string(), (sum(|t| t.entry_t) as i64).to_string(), (sum(|t| t.exit_t) as i64).to_string()], ["trades", "sum_in", "sum_out"].map(|k| w[k].clone()), "{at}");
        assert!(near(sum(|t| t.ret), &w["sum_ret"]), "{at}: {} and {}", sum(|t| t.ret), w["sum_ret"]);
    }
    for s in c.sets { assert!(seen.get(s.name).is_some_and(|n| *n > 0), "{id} {}: not compared, or no signal on any coin", s.name) }
    let n = seen.values().sum();
    println!("{id}: {n} signals");
    n
}
#[test]
fn breaks_of_structure() { assert!(says("structure_breaks") > 100) }
#[test]
fn trends_dips_and_lines() {
    assert_eq!(says("adx_rules"), 680);
    assert_eq!(says("dip_to_average"), 66);
    assert!(says("regression_channel") > 10_000);
    assert!(says("pivot_lines") > 5_000);
}

/// Two conditions decide nothing on the bars above: three bars in order (dip_to_average), and the averages that begin with bar 200 (bos_trend). Here the dip on 2h and 4h bars, and the breaks on stretches of 700.
#[test]
fn on_more_bars() {
    for w in rows("moved_D_more.csv") {
        let (c, num) = (find(&w["candidate"]).unwrap(), |k: &str| w[k].parse::<usize>().unwrap());
        let (set, mut b) = (c.sets.iter().find(|s| s.name == w["rule"]).unwrap(), coin(&w["coin"], &w["tf"]).sig);
        let r = num("first")..num("first") + num("bars");
        for x in [&mut b.t, &mut b.o, &mut b.h, &mut b.l, &mut b.c, &mut b.v, &mut b.rate] { *x = x[r.clone()].to_vec() }
        let d = (c.signal)(&b, &set.p).dir;
        let n = |s: i8| d.iter().filter(|x| **x == s).count();
        assert_eq!([n(1), n(-1), (0..d.len()).filter(|k| d[*k] != 0).sum()], ["longs", "shorts", "sum_bar"].map(num), "{w:?}");
    }
}
/// Stop, target, time and way out: entered where the original entered, a trade ends on the same bar at the same price.
#[test]
fn trades_end_where_they_ended() {
    let (mut bars, mut said, mut n): (BTreeMap<(String, &str), Sym>, BTreeMap<(String, String), sim::Signals>, _) = (BTreeMap::new(), BTreeMap::new(), 0);
    for w in rows("moved_D_trades.csv") {
        let (id, name) = w["rule"].split_once('/').unwrap();
        let (c, num) = (find(id).unwrap(), |k: &str| w[k].parse::<f64>().unwrap());
        let set = c.sets.iter().find(|s| s.name == name).unwrap();
        let b = &bars.entry((w["coin"].clone(), set.tf)).or_insert_with(|| coin(&w["coin"], set.tf)).sig;
        let g = said.entry((w["coin"].clone(), w["rule"].clone())).or_insert_with(|| (c.signal)(b, &set.p));
        let (side, e) = (num("side") as i8, b.t.iter().position(|t| *t == num("entry")).unwrap());
        assert_eq!(g.dir[e - 1], side, "{w:?}: no such signal");
        let out: Vec<bool> = std::iter::once(false).chain(if side < 0 && !g.exit_short.is_empty() { &g.exit_short } else { &g.exit }.iter().copied()).collect();
        let (i, j, price, why, _) = sim::one(b, &out, e, side, &set.rules, 0.0, None).unwrap();
        assert!(i == e && b.t[j] == num("exit") && near(price, &w["price"]), "{w:?}: {why} at {} for {price}", b.t[j]);
        n += 1;
    }
    println!("{n} trades end alike");
    assert!(n > 400);
}
/// Hourly perpetual bars. Times of entry, sides, and what the price made; `apart` = entries left out on both sides.
#[test]
fn hour_trail() {
    let (c, l, mut bars, mut n) = (find("hour_trail").unwrap(), rows("hour_trail.csv"), BTreeMap::new(), 0);
    for s in c.sets { assert!(l.iter().any(|w| w["rule"] == s.name), "{} is not compared", s.name) }
    for w in l {
        let (set, num) = (c.sets.iter().find(|s| s.name == w["rule"]).unwrap(), |k: &str| w[k].parse::<f64>().unwrap());
        let s = bars.entry(w["file"].clone()).or_insert_with_key(|f| load(&asked(), ("binance", "perp", f.split(' ').nth(1).unwrap()), "1h", "1h", NOW).unwrap());
        let run = sim::simulate(s, &(c.signal)(&s.sig, &set.p), &set.rules, COST, 0, s.path.t[0]).unwrap();
        let r: Vec<_> = run.trades.iter().filter(|t| num("from") <= t.entry_t && t.entry_t <= num("to") && !w["apart"].split(' ').any(|x| x == t.entry_t.to_string())).collect();
        let side = |d: i8| r.iter().filter(|t| t.side == d).count();
        let (got, made) = ([side(1), side(-1), r.iter().map(|t| t.entry_t as usize).sum()], r.iter().map(|t| t.side as f64 * (t.exit / t.entry - 1.0)).sum::<f64>());
        assert!(got.map(|x| x.to_string()) == ["longs", "shorts", "sum_entry"].map(|k| w[k].clone()) && near(made, &w["sum_ret"]), "{w:?}\n   got {got:?} {made}\n{:?}", r.iter().map(|t| (t.entry_t, t.exit_t, t.reason)).collect::<Vec<_>>());
        n += r.len();
    }
    println!("hour_trail: {n} trades equal");
}
#[test]
fn known_dates() {
    let (c, l) = (find("known_dates").unwrap(), rows("known_dates.csv"));
    for s in c.sets { assert!(l.iter().any(|w| w["rule"] == s.name), "{} is not compared", s.name) }
    for w in l {
        let set = c.sets.iter().find(|s| s.name == w["rule"]).unwrap();
        let s = match w["file"].split(' ').collect::<Vec<_>>()[..] { [_, c, tf] => coin(c, tf), _ => etf(&w["file"]) };
        let r = sim::simulate(&s, &(c.signal)(&s.sig, &set.p), &set.rules, COST, 0, s.span().0).unwrap().trades;
        assert!(r.iter().all(|t| t.reason == "signal_exit"), "{w:?}");
        let n = |d: i8| r.iter().filter(|t| t.side == d).count();
        let got = [n(1), n(-1), r.iter().map(|t| t.entry_t as usize).sum(), r.iter().map(|t| t.exit_t as usize).sum()];
        assert_eq!(got.map(|x| x.to_string()), ["longs", "shorts", "sum_entry", "sum_exit"].map(|k| w[k].clone()), "{w:?}");
        let made: f64 = r.iter().map(|t| t.side as f64 * (t.exit / t.entry - 1.0)).sum();
        assert!(near(made, &w["sum_ret"]), "{w:?}: {made}");
    }
}
/// The bundle on the fixed copy of the bundles: coins and days; of a pair also the hours until it is back.
#[test]
fn ranks_and_pairs() {
    use at_lab::wide::{all, legs, world, COINS, VENUES, X};
    let b = all().iter().find(|b| b.id == "ranks_and_pairs").unwrap();
    let w = world(&at_lab::llm::main_tree(&root()).unwrap().join("results/lab/wide/world_20270102"), b).unwrap();
    let (l, mut bad, mut n) = (rows("ranks_and_pairs.csv"), vec![], 0);
    for r in b.rules { assert!(l.iter().any(|w| w["rule"] == r.0), "{} is not compared", r.0) }
    for old in &l {
        let x = X::new(&w, b, VENUES.iter().position(|v| v.0 == old["exchange"]).unwrap());
        let r = b.rules.iter().find(|r| r.0 == old["rule"]).unwrap().1(&x);
        let mut a = [0usize; 6];
        // a choice whose week would end after the bars was none for the original
        let last = if old["rule"] == "week_ranks" { b.end as f64 - 7.0 * 86400.0 } else { f64::MAX };
        for l in legs(&x, &r).unwrap() {
            let c = COINS.iter().position(|c| *c == l.coin).unwrap();
            let mut k = 0;
            while k < l.says.dir.len() {
                let (d, t) = (l.says.dir[k], l.bars.t[k]);
                k += 1;
                // the loop of the original begins on the 31st day of a coin listed later, its average is there on the 30th
                let listed = l.bars.t[0] > b.start as f64 && t < (l.bars.t[0] / 86400.0).floor() * 86400.0 + 30.0 * 86400.0;
                if d == 0 || t >= last || r.out.is_some() && listed { continue }
                let mut hours = 0;
                if r.out.is_some() {
                    let Some(out) = (k..l.says.dir.len()).find(|m| l.says.exit[*m]) else { break };
                    if out + 1 == l.says.dir.len() { break }                        // the original does not look at the last day
                    (hours, k) = (((l.bars.t[out] - t) / 3600.0) as usize, out + 1);
                }
                for (a, v) in a.iter_mut().zip([usize::from(d > 0), usize::from(d < 0), t as usize, c * (t / 86400.0) as usize, usize::from(r.out.is_some()), hours]) { *a += v }
            }
        }
        if !old["made"].is_empty() {
            // what each choice made from its first open to its last, before costs; a short whose coin doubled meanwhile ends there, the originals had no stop: counted only
            let mut lost = 0;
            let rules = sim::Rules { hold: r.hold, open_first: true, ..sim::PLAIN };
            // each choice by itself: played in a row, the simulator would end a coin for good at its first lost short
            let made: f64 = legs(&x, &r).unwrap().iter().flat_map(|l| (0..l.says.dir.len()).filter(|k| l.says.dir[*k] != 0 && l.bars.t[*k] < last).map(|k| (l, k)).collect::<Vec<_>>()).map(|(l, k)| {
                let side = l.says.dir[k];
                let (i, _, price, why, _) = sim::one(&l.bars, &[], k + 1, side, &rules, 0.0, Some(l.says.line[k])).unwrap();
                if why == "disaster_sl" { lost += 1; return 0.0 }
                assert_eq!(why, "time_stop", "{} {}", l.coin, l.bars.t[k]);
                side as f64 * (price / l.bars.o[i] - 1.0)
            }).sum();
            if !near(made, &old["made"]) || lost.to_string() != old["lost"] { bad.push(format!("{old:?}\n   made {made}, lost {lost}")) }
        }
        if a.map(|x| x.to_string()) != ["longs", "shorts", "sum_t", "sum_coin", "tries", "hours"].map(|k| old[k].clone()) { bad.push(format!("{old:?}\n   got {a:?}")) }
        n += a[0] + a[1];
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    println!("ranks_and_pairs: {} lines, {n} choices equal", l.len());
}
/// No moved rule sees the future: bar by bar, the signal from the bars so far is the one from all of them.
#[test]
fn nothing_looks_ahead() {
    for id in ["hour_trail", "structure_breaks", "adx_rules", "dip_to_average", "regression_channel", "pivot_lines", "known_dates"] {
        let c = find(id).unwrap();
        for set in c.sets {
            let mut b = if set.name == "tax_short" { etf("ohlcv/SPY_1d") } else if id == "hour_trail" { load(&asked(), ("binance", "perp", "SOL"), "1h", "1h", NOW).unwrap() } else { coin("SOL", set.tf) }.sig;
            for x in [&mut b.t, &mut b.o, &mut b.h, &mut b.l, &mut b.c, &mut b.v, &mut b.rate] { let n = x.len(); x.drain(..n.saturating_sub(if id == "hour_trail" { 8000 } else { 800 })); }
            assert_eq!(at_lab::judge::looks_ahead(c.signal, &b, &set.p, 4), (0, None), "{id} {}", set.name);
        }
    }
}
