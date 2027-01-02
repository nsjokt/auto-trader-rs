#![cfg(private)]
//! Do the rules moved from the archive branch (M112, part B) say what their Python originals said? Bars = the fixed copy m89_20261221, expected values = the original functions run on the same bars (tests/golden/m112).
use at_lab::candidates::find;
use at_lab::data::{load, Sym};
use at_lab::sim;
use at_ops::text::csv;
use std::collections::BTreeMap;
use std::path::PathBuf;

const NOW: f64 = 1_798_300_000.0;                        // 2026-12-26 — every bar of the copy ended before it
fn root() -> PathBuf { PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")) }
/// The bars of the copy, with what Binance answered about the missing ones beside them.
fn asked() -> PathBuf {
    static DIR: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
        let d = std::env::temp_dir().join(format!("at-lab-moved-b-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();      // nothing left over = nothing to remove
        std::fs::create_dir_all(&d).unwrap();
        for x in ["ohlcv", "futures"] { std::os::unix::fs::symlink(root().join("data/snapshots/m89_20261221").join(x), d.join(x)).unwrap() }
        std::fs::copy(root().join("tests/golden/m104/holes.json"), d.join("holes.json")).unwrap();
        d
    });
    DIR.clone()
}
fn rows(name: &str) -> Vec<BTreeMap<String, String>> {
    let mut t = csv(&std::fs::read_to_string(root().join("tests/golden/m112").join(name)).unwrap()).into_iter();
    let head = t.next().unwrap();
    t.map(|r| head.iter().cloned().zip(r).collect()).collect()
}
fn num(r: &BTreeMap<String, String>, k: &str) -> f64 { r[k].parse().unwrap_or_else(|e| panic!("{k}: {e}")) }
fn near(a: f64, b: f64) -> bool { (a - b).abs() <= 1e-9 * b.abs().max(1.0) }
const COST: f64 = 0.0012;
/// 2022-11-09 to 11-19: some funding was settled every two hours then. The original added the rates of a bar, the lab knows the last one.
const ODD: (f64, f64) = (1_667_952_000.0, 1_668_902_400.0);

/// Signals added up per coin and rule, and the trades made of them where the original filled like the lab. A rule is named set@interval when the set has no interval of its own. → rules compared
fn says(id: &str) -> usize {
    let (c, mut bars): (_, BTreeMap<(String, String), Sym>) = (find(id).unwrap(), BTreeMap::new());
    let (w, market) = (rows(&format!("{id}.csv")), if c.market.is_empty() { "spot" } else { c.market });
    let mut bad = vec![];
    for w in &w {
        let (name, at) = w["rule"].split_once('@').unwrap_or((&w["rule"], ""));
        let set = c.sets.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no set {name}"));
        let tf = if set.tf.is_empty() { at } else { set.tf };
        let who = format!("{id} {} {}", w["coin"], w["rule"]);
        let s = bars.entry((w["coin"].clone(), tf.into())).or_insert_with(|| load(&asked(), ("binance", market, &w["coin"]), tf, "", NOW).unwrap());
        let g = (c.signal)(&s.sig, &set.p);
        let odd = |t: f64| id == "funding_jump" && (ODD.0..ODD.1).contains(&t);
        let acts: Vec<usize> = (0..g.dir.len()).filter(|k| g.dir[*k] != 0 && !odd(s.sig.t[*k])).collect();
        let outs: Vec<usize> = (0..g.exit.len()).filter(|k| g.exit[*k]).collect();
        let side = |d: i8| acts.iter().filter(|k| g.dir[**k] == d).count();
        let got = [g.dir.len(), side(1), side(-1), acts.iter().map(|k| s.sig.t[*k] as usize).sum(), outs.len(), outs.iter().sum()].map(|x| x.to_string());
        let want = ["bars", "longs", "shorts", "sum_t", "exits", "sum_exit"].map(|k| w[k].clone());
        if got != want { bad.push(format!("{who}: {got:?}, the original {want:?}")) }
        if acts.is_empty() { bad.push(format!("{who}: no signal at all")) }
        if !w["sum_stop"].is_empty() { let stop: f64 = acts.iter().map(|k| g.line[*k]).sum(); if !near(stop, num(w, "sum_stop")) { bad.push(format!("{who}: stops {stop}, the original {}", w["sum_stop"])) } }
        if w["trades"].is_empty() { continue }
        let mut t = sim::simulate(s, &g, &set.rules, COST, 0, s.span().0).unwrap().trades;
        if t.last().is_some_and(|t| t.reason == "liquidated") { t.pop(); }      // a short whose price doubled: the lab stops there, the original went on with less than nothing. Compared up to it
        let got = [t.len() as f64, t.iter().map(|t| t.entry_t).sum(), t.iter().map(|t| t.exit_t).sum(), t.iter().map(|t| t.ret).sum()];
        let want = ["trades", "sum_opened", "sum_closed", "sum_ret"].map(|k| num(w, k));
        if !(got[..3] == want[..3] && near(got[3], want[3])) { bad.push(format!("{who}: trades {got:?}, the original {want:?}")) }
    }
    assert!(bad.is_empty(), "{} of {} rows\n{}", bad.len(), w.len(), bad.join("\n"));
    w.len()
}
#[test]
fn ma_distance() { assert_eq!(says("ma_distance"), 58) }
#[test]
fn breakouts() { assert_eq!(says("breakouts"), 12) }
#[test]
fn recombination() { assert_eq!(says("recombination"), 40) }
#[test]
fn hold_while() { assert_eq!(says("hold_while"), 6) }
#[test]
fn deep_dip() { assert_eq!(says("deep_dip"), 2) }
#[test]
fn volume_divergence() { assert_eq!(says("volume_divergence"), 4) }
#[test]
fn funding_jump() { assert_eq!(says("funding_jump"), 3) }

/// Where the fills cannot be the same, how many trades are: [of the lab, of the original, opened together, of those closed on the same bar]. ranges: the stop is measured from the close of the signal, not from the next open. volume_divergence: out at the next open, not at the close of the last day.
fn alike(id: &str, name: &str, coin: &str) -> [usize; 4] {
    let (c, w) = (find(id).unwrap(), rows(&format!("{id}_{name}_trades_{}.csv", coin.to_lowercase())));
    let set = c.sets.iter().find(|s| s.name == name).unwrap();
    let s = load(&asked(), ("binance", "spot", coin), set.tf, "", NOW).unwrap();
    let t = sim::simulate(&s, &(c.signal)(&s.sig, &set.p), &set.rules, COST, 0, s.span().0).unwrap().trades;
    let hit: Vec<_> = t.iter().filter_map(|t| w.iter().find(|w| num(w, "opened") == t.entry_t && num(w, "side") == t.side as f64).map(|w| (t, w))).collect();
    let sum = |x: f64| x * 100.0;
    println!("{id} {name} {coin}: lab {} trades {:+.1} %, original {} trades {:+.1} %, {} opened together, of them {} closed on the same bar", t.len(), sum(t.iter().map(|t| t.ret).sum()), w.len(), sum(w.iter().map(|w| num(w, "ret")).sum()), hit.len(), hit.iter().filter(|(t, w)| num(w, "closed") == t.exit_t).count());
    [t.len(), w.len(), hit.len(), hit.iter().filter(|(t, w)| num(w, "closed") == t.exit_t).count()]
}
#[test]
fn fills_that_differ_by_design() {
    let all: Vec<_> = [("ma_distance", "ranges"), ("volume_divergence", "win100"), ("volume_divergence", "win200")].into_iter().flat_map(|(i, n)| ["BTC", "SOL"].map(|c| alike(i, n, c))).collect();
    assert_eq!(all, [[273, 273, 273, 273], [200, 200, 200, 200], [27, 27, 27, 25], [26, 26, 26, 26], [15, 15, 15, 14], [17, 17, 17, 17]]);
}

/// The rules that look at BTC, on five exchanges of the fixed copy of tests/wide.rs: signals and ways out added up over the coins, hours held, and how far the stop stands from the close.
#[test]
fn days() {
    use at_lab::wide::{all, legs, world, Stop, VENUES, X};
    let b = all().iter().find(|b| b.id == "days").unwrap();
    let w = world(&at_lab::llm::main_tree(&root()).unwrap().join("results/lab/wide/world_20270102"), b).unwrap();
    let (want, mut got, mut bad) = (rows("days.csv"), 0, vec![]);
    for (v, name) in VENUES.iter().enumerate().map(|(i, v)| (i, v.0)) {
        let x = X::new(&w, b, v);
        for (n, rule) in b.rules {
            let (r, w) = (rule(&x), want.iter().find(|w| w["exchange"] == name && w["rule"] == *n));
            let Some(l) = legs(&x, &r) else { assert!(w.is_none(), "{name} {n}: the original ran here"); continue };
            let w = w.unwrap_or_else(|| panic!("{name} {n}: the original did not run here"));
            let mut a = [l.len(), 0, 0, 0, 0, 0, 0, r.hold];
            for l in &l {
                let out: Vec<usize> = (0..l.says.exit.len()).filter(|k| l.says.exit[*k]).collect();
                assert_eq!(l.says.exit, l.says.exit_short);
                for (a, x) in a[1..].iter_mut().zip([l.bars.t.len(), 0, 0, 0, out.len(), out.iter().sum()]) { *a += x }
                for (k, d) in l.says.dir.iter().enumerate().filter(|x| *x.1 != 0) {
                    a[if *d > 0 { 2 } else { 3 }] += 1;
                    a[4] += l.bars.t[k] as usize;
                    assert!(near(l.says.line[k] / l.bars.c[k], 1.0 - *d as f64 * num(w, "stop")), "{name} {n}: the stop");
                }
            }
            assert!(matches!(r.stop, Stop::Share(_)));
            let now = a.map(|x| x.to_string());
            let then = ["coins", "bars", "longs", "shorts", "sum_t", "exits", "sum_exit", "hold"].map(|k| w[k].clone());
            if now != then { bad.push(format!("{name} {n}\n  now  {now:?}\n  then {then:?}")) }
            got += 1;
        }
    }
    assert!(bad.is_empty(), "{} of {} differ\n{}", bad.len(), want.len(), bad.join("\n"));
    assert_eq!((got, want.len()), (31, 31));
}
