#![cfg(private)]
//! Do the rules moved from the archived Python trade as the originals did? Data = the fixed copy m89_20261221, expected values = the originals run on the same copy (tests/golden/m112).
//! Compared per file and rule: how many were bought and sold, the sum of the entry times, and the sum of what each made before costs — that holds the exits, the stops and the prices.
use at_lab::candidates::find;
use at_lab::data::{build, load, Bars, Sym};
use at_lab::sim;
use at_ops::text::csv;
use at_runtime::data::read_cols;
use std::collections::BTreeMap;
use std::path::PathBuf;

const NOW: f64 = 1_798_300_000.0;
fn root() -> PathBuf { PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")) }
fn data() -> PathBuf { root().join("data/snapshots/m89_20261221") }
/// The bars of the copy, with what the exchange answered about the missing ones beside them.
fn asked() -> PathBuf {
    static DIR: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
        let d = std::env::temp_dir().join(format!("at-lab-moved-c-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();      // nothing left over = nothing to remove
        std::fs::create_dir_all(&d).unwrap();
        for x in ["ohlcv", "futures"] { std::os::unix::fs::symlink(data().join(x), d.join(x)).unwrap() }
        std::fs::copy(root().join("tests/golden/m104/holes.json"), d.join("holes.json")).unwrap();
        d
    });
    DIR.clone()
}
/// "spot BTC 1d 1h" = a coin with signal bars of a day filled on hours; anything else = a file of daily bars of a stock, an ETF or an index as it is.
fn bars(name: &str) -> Sym {
    if let [market, base, tf, path] = name.split(' ').collect::<Vec<_>>()[..] { return load(&asked(), ("binance", market, base), tf, if path == "-" { "" } else { path }, NOW).unwrap() }
    let mut c = read_cols(&data().join(format!("{name}.parquet")), &["open_time", "open", "high", "low", "close", "volume"]).unwrap().into_iter();
    let t = c.next().unwrap().i().unwrap().into_iter().map(|x| x as f64 / 1e9).collect();
    let mut f = || c.next().unwrap().f().unwrap();
    build(Bars { tf: 86400.0, t, o: f(), h: f(), l: f(), c: f(), v: f(), ..Default::default() }, 86400.0, false, &[], name.into()).unwrap()
}
fn trades(id: &str, file: &str) -> usize {
    let mut t = csv(&std::fs::read_to_string(root().join("tests/golden/m112").join(file)).unwrap()).into_iter();
    let head = t.next().unwrap();
    let (c, mut seen, mut bad, mut all): (_, BTreeMap<String, Sym>, Vec<String>, usize) = (find(id).unwrap(), BTreeMap::new(), vec![], 0);
    let want: Vec<BTreeMap<String, String>> = t.map(|r| head.iter().cloned().zip(r).collect()).collect();
    for s in c.sets { assert!(want.iter().any(|w| w["rule"] == s.name), "{} is not compared with anything", s.name) }
    for w in &want {
        let n = |k: &str| w[k].parse::<f64>().unwrap();
        let (s, set) = (seen.entry(w["file"].clone()).or_insert_with_key(|k| bars(k)), c.sets.iter().find(|s| s.name == w["rule"]).unwrap());
        let run = sim::simulate(s, &(c.signal)(&s.sig, &set.p), &set.rules, 0.001, 0, s.path.t[0]).unwrap();
        let l: Vec<_> = run.trades.iter().filter(|t| n("from") <= t.entry_t && t.entry_t <= n("to") && !w["apart"].split(' ').any(|x| x == t.entry_t.to_string())).collect();
        assert!(l.iter().all(|t| t.reason != "eod"), "{w:?}: one is still open at the end");
        let side = |d: i8| l.iter().filter(|t| t.side == d).count();
        let (got, ret) = ([side(1), side(-1), l.iter().map(|t| t.entry_t as usize).sum()], l.iter().map(|t| t.side as f64 * (t.exit / t.entry - 1.0)).sum::<f64>());
        if got != [n("longs") as usize, n("shorts") as usize, w["sum_entry"].parse().unwrap()] || (ret - n("sum_ret")).abs() > 1e-9 * n("sum_ret").abs().max(1.0) { bad.push(format!("{w:?}\n   got {got:?} {ret}")) }
        all += l.len();
    }
    assert!(bad.is_empty(), "{} of {} differ\n{}", bad.len(), want.len(), bad.join("\n"));
    println!("{id}: {} lines, {all} trades equal", want.len());
    all
}

#[test]
fn calendar_days() { assert!(trades("calendar_days", "calendar_days.csv") > 6000) }
#[test]
fn slow_trend() { assert!(trades("slow_trend", "slow_trend.csv") > 100) }
#[test]
fn volume_surge() { assert!(trades("volume_surge", "volume_surge.csv") > 100) }
#[test]
fn contra_variants() { assert!(trades("contra_variants", "contra_variants.csv") > 100) }

/// Bundles: every signal of a rule on one exchange (which coins, which hours), and where a rule leaves by itself how many hours its trades would last. to = signals from then on are left out. Data = the fixed copy of the bundles.
fn says(id: &str, to: fn(&str) -> f64) -> usize {
    use at_lab::wide::{all, legs, world, COINS, VENUES, X};
    let b = all().iter().find(|b| b.id == id).unwrap();
    let w = world(&at_lab::llm::main_tree(&root()).unwrap().join("results/lab/wide/world_20270102"), b).unwrap();
    let want: Vec<Vec<String>> = csv(&std::fs::read_to_string(root().join(format!("tests/golden/m112/{id}.csv"))).unwrap()).into_iter().skip(1).collect();
    for r in b.rules { assert!(want.iter().any(|w| w[1] == r.0), "{} is not compared with anything", r.0) }
    let (mut bad, mut all) = (vec![], 0);
    for old in &want {
        let x = X::new(&w, b, VENUES.iter().position(|v| v.0 == old[0]).unwrap());
        let r = b.rules.iter().find(|r| r.0 == old[1]).unwrap().1(&x);
        let mut a = [0usize; 6];
        for l in legs(&x, &r).unwrap() {
            let (mut free, n, coin) = (0, l.bars.t.len(), COINS.iter().position(|c| *c == l.coin).unwrap());
            for (k, d) in l.says.dir.iter().enumerate().filter(|x| *x.1 != 0 && l.bars.t[x.0] < to(&old[1])) {
                a[if *d > 0 { 0 } else { 1 }] += 1;
                a[2] += l.bars.t[k] as usize;
                a[3] += coin * (l.bars.t[k] / 86400.0) as usize;
                if k < free || l.says.exit.is_empty() { continue }
                free = k + r.hold;
                let out = (k + 1..n.min(k + 1 + r.hold)).find(|m| l.says.exit[*m]).unwrap_or(k + r.hold) + 1;
                a[4] += 1;
                a[5] += ((l.bars.t[out] - l.bars.t[k]) / 3600.0) as usize;
            }
        }
        let then: Vec<usize> = old[2..].iter().map(|x| x.parse().unwrap()).collect();
        if a[..] != then[..] { bad.push(format!("{} {}\n  now  {a:?}\n  then {then:?}", old[0], old[1])) }
        all += a[0] + a[1];
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    println!("{id}: {} lines, {all} signals equal", want.len());
    all
}
#[test]
fn basis() { assert!(says("basis", |r| if r == "A01" { 1_766_620_800.0 } else { f64::MAX }) > 1000) }      // A01 looks at nothing whose four days would end after the bars (2025-12-25)
#[test]
fn korea_ranks() { assert!(says("korea_ranks", |r| 1_767_225_600.0 - 86400.0 * r.rsplit('_').next().unwrap().parse::<f64>().unwrap()) > 1000) }      // nor does a choice count whose days would end after them
/// No rule of parts B and C sees the future: bar by bar, the signal from the bars so far is the one from all of them. The stretch of 069500 has a day in it on which Korea was closed for once.
#[test]
fn nothing_looks_ahead() {
    for id in ["breakouts", "deep_dip", "funding_jump", "hold_while", "ma_distance", "recombination", "volume_divergence", "calendar_days", "contra_variants", "slow_trend", "volume_surge"] {
        let c = find(id).unwrap();
        for set in c.sets {
            let tf = if set.tf.is_empty() { "1d" } else { set.tf };
            let mut l = vec![(load(&asked(), ("binance", if c.market.is_empty() { "spot" } else { c.market }, "SOL"), tf, "", NOW).unwrap().sig, 0)];
            if tf == "1d" && ["calendar_days", "slow_trend"].contains(&id) { for f in ["SPY_1d", "069500.KS_1d"] { let b = bars(&format!("ohlcv/{f}")).sig; let from = b.t.len() / 2; l.push((b, from)) } }
            let mut asked_once = false;
            for (mut b, from) in l {
                for x in [&mut b.t, &mut b.o, &mut b.h, &mut b.l, &mut b.c, &mut b.v, &mut b.rate] { *x = x.iter().skip(from).take(700).copied().collect() }
                if !(c.signal)(&b, &set.p).stop.is_empty() { continue }      // the calendar of a stock market on a coin is refused as a whole
                assert_eq!(at_lab::judge::looks_ahead(c.signal, &b, &set.p, 4), (0, None), "{id} {} from {from}", set.name);
                asked_once = true;
            }
            assert!(asked_once, "{id} {} was refused everywhere", set.name);
        }
    }
}
/// The breakout on the bar a trade is left on cannot be bought at the same open: the rule must not wait for a trade nobody made.
#[test]
fn a_breakout_on_the_bar_of_the_exit_is_not_waited_for() {
    const D: f64 = 86400.0;
    let close = |k: usize| -> f64 { if k < 60 { 100.0 } else if k < 86 { 110.0 } else if k < 92 { 105.0 } else { 100.0 } };
    let mut b = Bars { tf: D, ..Default::default() };
    for k in 0..140 {
        let (o, c) = (close(k.max(1) - 1), close(k));
        b.t.push(k as f64 * D); b.o.push(o); b.h.push(o.max(c) + 1.0); b.l.push(if k == 86 || k == 92 { c - 0.5 } else { o.min(c) - 1.0 }); b.c.push(c); b.v.push(1.0);
    }
    let fund: Vec<(i64, f64)> = (0..=140).map(|k| (k * 86_400_000, if k <= 60 { -0.001 } else { 0.001 })).collect();
    let (s, c) = (build(b, D, false, &fund, "made up".into()).unwrap(), find("contra_variants").unwrap());
    let set = c.sets.iter().find(|s| s.name == "low_10").unwrap();
    let run = sim::simulate(&s, &(c.signal)(&s.sig, &set.p), &sim::Rules { path: "", hold: 30, ..set.rules }, 0.0012, 0, 0.0).unwrap();
    assert_eq!(run.trades[0].reason, "signal_exit");
    assert!(run.trades.len() == 2 && run.trades[1].entry_t == 93.0 * D, "the short breakout of day 92: {:?}", run.trades.iter().map(|t| t.entry_t / D).collect::<Vec<_>>());
}
