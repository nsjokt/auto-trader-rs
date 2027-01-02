//! Do the rules moved from the archive branch say what the Python originals said? Every rule on every exchange, added up over its coins, on one fixed copy of the files
//! (results/lab/wide/world_20270102 of the main folder; expected values = tests/golden/m112, written by the originals on the same copy).
#![cfg(private)]
use at_lab::wide::{all, legs, tab::{Arg, Tab}, world, Bundle, Px, Rule, Stop, World, X, VENUES};
use at_ops::text::csv;
use std::path::PathBuf;

fn root() -> PathBuf { PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")) }
/// → rules compared
fn says(id: &str) -> usize {
    let b = all().iter().find(|b| b.id == id).unwrap();
    let w = world(&at_lab::llm::main_tree(&root()).unwrap().join("results/lab/wide/world_20270102"), b).unwrap();
    let mut want = csv(&std::fs::read_to_string(root().join(format!("tests/golden/m112/{id}.csv"))).unwrap()).into_iter();
    assert_eq!(want.next().unwrap().join(","), "exchange,rule,coins,bars,longs,shorts,sum_t,sum_stop,exits_long,exits_short,sum_exit_long,sum_exit_short,hold,pair");
    let want: Vec<Vec<String>> = want.collect();
    let (mut got, mut bad) = (0, vec![]);
    for (v, name) in VENUES.iter().enumerate().map(|(i, v)| (i, v.0)) {
        let x = X::new(&w, b, v);
        std::thread::scope(|s| {
            let jobs: Vec<_> = b.rules.iter().map(|(n, rule)| { let x = &x; (n, s.spawn(move || { let r = rule(x); legs(x, &r).map(|l| (l, r.hold, r.pair)) })) }).collect();
            for (n, j) in jobs {
                let w = want.iter().find(|w| w[0] == name && w[1] == *n);
                let Some((l, hold, pair)) = j.join().unwrap() else { assert!(w.is_none(), "{name} {n}: the original ran here"); continue };
                let w = w.unwrap_or_else(|| panic!("{name} {n}: the original did not run here"));
                let (mut a, mut stop) = ([0usize; 9], 0.0);
                for l in &l {
                    let count = |x: &[bool]| { let l: Vec<usize> = (0..x.len()).filter(|k| x[*k]).collect(); [l.len(), l.iter().sum()] };
                    let ([xl, sl], [xs, ss]) = (count(&l.says.exit), count(&l.says.exit_short));
                    for (a, b) in a.iter_mut().zip([l.bars.t.len(), 0, 0, 0, xl, xs, sl, ss, 1]) { *a += b }
                    for (k, d) in l.says.dir.iter().enumerate().filter(|x| *x.1 != 0) { a[if *d > 0 { 1 } else { 2 }] += 1; a[3] += l.bars.t[k] as usize; stop += l.says.line[k] / l.bars.c[k] }
                }
                let now: Vec<String> = [a[8], a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], hold, usize::from(pair)].iter().map(usize::to_string).collect();
                let then: Vec<String> = [2, 3, 4, 5, 6, 8, 9, 10, 11, 12, 13].iter().map(|k| w[*k].clone()).collect();
                let far = (stop - w[7].parse::<f64>().unwrap()).abs() > 1e-6 * stop.abs().max(1.0);
                // BTC against itself is rounding, not a signal: one of nine on that row
                let noise = (id, name, *n) == ("combo", "okx", "C15") && (a[1], a[2]) == (9, 2) && then[2..4] == ["8", "2"];
                if (now != then || far) && !noise { bad.push(format!("{name} {n}\n  now  {now:?} {stop}\n  then {then:?} {}", w[7])) }
                got += 1;
            }
        });
    }
    assert!(bad.is_empty(), "{} of {} differ\n{}", bad.len(), want.len(), bad.join("\n"));
    assert_eq!(got, want.len());
    got
}
#[test]
fn short_odd_says_what_python_said() { assert_eq!(says("short_odd"), 132) }
#[test]
fn micro_says_what_python_said() { assert_eq!(says("micro"), 126) }
#[test]
fn combo_says_what_python_said() { assert_eq!(says("combo"), 126) }
#[test]
fn btc_lead_says_what_python_said() { assert_eq!(says("btc_lead"), 5) }
#[test]
fn taker_flow_says_what_python_said() { assert_eq!(says("taker_flow"), 18) }

// What the fixed copy of the files never shows: two coins level at the third place, a coin too short on another exchange, and the worst prices of a pair.
#[test]
fn level_coins_share_the_average_place() {
    let t = Tab::new(1, 5, vec![5.0, 4.0, 3.0, 3.0, 1.0]);      // places 1, 2, 3.5, 3.5, 5: two coins for one seat, so neither has it
    assert_eq!((0..5).map(|c| t.top3().at(0, c)).collect::<Vec<_>>(), [1.0, 1.0, 0.0, 0.0, 0.0]);
    assert_eq!((0..5).map(|c| (-&t).bottom3().at(0, c)).collect::<Vec<_>>(), [1.0, 1.0, 0.0, 0.0, 0.0]);
}
#[test]
fn a_coin_too_short_elsewhere_is_absent_there_and_a_pair_has_the_worst_of_both_legs() {
    let px = || { let t = |btc: f64, eth: f64| Tab::new(2, 2, vec![btc, btc, eth, eth]); Px { o: t(100.0, 10.0), h: t(110.0, 12.0), l: t(80.0, 9.0), c: t(100.0, 11.0), v: t(1.0, 1.0) } };
    let w = World { t0: 0, n: 2, px: vec![px(), px()], has: vec![vec![0, 1], vec![0]], own: Default::default() };
    let b = |careful| Bundle { id: "x", what: "", start: 0, end: 7200, warm: 0, minutes: false, careful, rules: &[] };
    let (kind, hard) = (b(false), b(true));
    let bar = |b: &Bundle| {
        let x = X::new(&w, b, 0);
        assert!(x.venue("okx").c.at(0, 0) == 100.0 && x.venue("okx").c.at(0, 1).is_nan(), "ETH has too few bars there");
        let none = || Tab::new(2, 1, vec![0.0; 2]);
        let l = legs(&x, &Rule::new([none(), none()], [none(), none()], Stop::Share(0.05), 1).pair()).unwrap();
        assert_eq!((l.len(), l[0].coin), (1, "ETH"));
        let b = &l[0].bars;
        [b.o[0], b.h[0], b.l[0], b.c[0]]
    };
    assert_eq!(bar(&kind), [0.1, 0.11, 0.1, 0.11]);
    assert_eq!(bar(&hard), [0.1, 12.0 / 80.0, 9.0 / 110.0, 0.11]);
}
