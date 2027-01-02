//! The two numbers about luck: against the worked example of the paper, and on made-up returns whose answer is known.
use at_lab::candidates::{Candidate, Set};
use at_lab::data::{build, Bars, Sym};
use at_lab::overfit::{below, best_of, notes, picked_by_luck, sure};
use at_lab::sim::{Rules, Signals, PLAIN};

const DAY: f64 = 86400.0;
/// 0–1, fixed by its two numbers.
fn dice(k: u64, i: u64) -> f64 { let z = (k * 1_000_003 + i + 7).wrapping_mul(0x9E37_79B9_7F4A_7C15); let z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9); ((z ^ (z >> 29)) >> 11) as f64 / (1u64 << 53) as f64 }

/// Bailey, López de Prado 2014: 100 tries spreading by 1/2 a year, Sharpe 2.5 a year on 1250 days (250 a year), skew -3, kurtosis 10 → floor 0.1132 a day, 90.04% sure.
#[test]
fn the_worked_example_of_the_paper() {
    assert!([(0.0, 0.5), (1.644854, 0.95), (-1.644854, 0.05), (2.326348, 0.99)].iter().all(|(x, p)| (below(*x) - p).abs() < 1e-6));
    let floor = best_of(100, 0.5 / 250.0);
    assert!((floor - 0.1132).abs() < 5e-5, "{floor}");
    let p = sure(2.5 / 250f64.sqrt(), floor, 1250, -3.0, 10.0).unwrap();
    assert!((p - 0.9004).abs() < 5e-4, "{p}");
    assert_eq!(best_of(1, 1.0), 0.0);
    assert!(best_of(10, 1.0) < best_of(100, 1.0) && best_of(100, 1.0) < best_of(100, 4.0));
}

#[test]
fn a_set_that_is_always_best_is_no_luck_and_one_that_only_shines_where_it_was_picked_is() {
    let noise = |k: u64, up: f64| (0..960u64).map(|i| (dice(k, i) - 0.5) * 0.02 + up).collect::<Vec<f64>>();
    assert_eq!(picked_by_luck(&[noise(1, 0.004), noise(2, 0.0), noise(3, 0.0)]), Some(0.0));
    assert_eq!(picked_by_luck(&[noise(2, 0.0), noise(3, 0.0), noise(1, 0.004)]), Some(0.0));
    // two sets that take turns, 60 days each: the better one of any half is the worse one of the rest
    let turn = |odd: u64| (0..960u64).map(|i| (dice(9, i % 60) - 0.5) * 0.02 + if (i / 60) % 2 == odd { 0.003 } else { -0.003 }).collect::<Vec<f64>>();
    assert_eq!(picked_by_luck(&[turn(0), turn(1)]), Some(1.0));
    // nothing but noise: a coin toss on average
    let mean = (0..30).map(|r| picked_by_luck(&(0..6).map(|k| noise(100 + r * 10 + k, 0.0)).collect::<Vec<_>>()).unwrap()).sum::<f64>() / 30.0;
    assert!((0.4..0.65).contains(&mean), "{mean}");
    assert_eq!((picked_by_luck(&[noise(1, 0.0)]), picked_by_luck(&[noise(1, 0.0)[..200].to_vec(), noise(2, 0.0)[..200].to_vec()]), picked_by_luck(&[noise(1, 0.0), noise(2, 0.0)[1..].to_vec()])), (None, None, None));
}

fn syms(n: usize) -> Vec<(String, Sym)> {
    let (mut b, mut p) = (Bars { tf: DAY, ..Default::default() }, 100.0);
    for i in 0..n { let o = p; p *= 1.0 + (dice(5, i as u64) - 0.47) * 0.03; b.t.push(i as f64 * DAY); b.o.push(o); b.h.push(o.max(p) * 1.001); b.l.push(o.min(p) * 0.999); b.c.push(p); b.v.push(1.0) }
    vec![("A".into(), build(b, DAY, false, &[], "test".into()).unwrap())]
}
fn every(b: &Bars, p: &[f64; 4]) -> Signals { Signals { dir: (0..b.t.len()).map(|i| i8::from(p[0] > 0.0 && i % p[0] as usize == 0)).collect(), ..Default::default() } }
fn cand(l: &[f64]) -> Candidate { let rules = Rules { hold: 3, ..PLAIN }; Candidate { id: "test", what: "", market: "", sets: Box::leak(l.iter().map(|x| Set { name: "x", tf: "1d", p: [*x, 0.0, 0.0, 0.0], rules }).collect::<Vec<_>>().into_boxed_slice()), signal: every } }

#[test]
fn what_a_candidate_is_told() {
    let say = |c: &Candidate, n: usize, tried: usize| notes(c, &c.sets[0], "1d", &syms(n), 0.001, tried).unwrap().into_iter().map(|x| x.value).collect::<Vec<_>>();
    let pct = |s: &str| s.split('%').next().unwrap().parse::<f64>().unwrap_or_else(|_| panic!("{s}"));
    let one = cand(&[5.0]);
    let (first, many) = (say(&one, 1500, 1), say(&one, 1500, 1000));
    assert!(first[0].contains("the best of 1 useless tries would show 0.00") && pct(&first[0]) > pct(&many[0]), "{first:?} {many:?}");
    assert!(first[1].contains("nothing was picked"));
    let two = say(&cand(&[5.0, 7.0, 11.0]), 1500, 3);
    assert!(two[1].ends_with("(3 parameter sets)") && (0.0..=100.0).contains(&pct(&two[1])), "{two:?}");
    // sets that stop trading on different days are still compared over the same time
    fn early(b: &Bars, p: &[f64; 4]) -> Signals { Signals { dir: (0..b.t.len()).map(|i| i8::from(i % p[0] as usize == 0 && i < 600 * p[0] as usize / 5)).collect(), ..Default::default() } }
    let l = say(&Candidate { signal: early, ..cand(&[5.0, 7.0]) }, 1500, 2);
    assert!(l[1].ends_with("(2 parameter sets)"), "{l:?}");
    // too little or nothing to say is not a number
    for l in [say(&cand(&[5.0, 7.0]), 100, 3), say(&cand(&[0.0]), 1500, 3)] { assert!(l[0].starts_with("unknown"), "{l:?}") }
}
/// Holding the market and nothing else is no skill, however much the market rose (M110.1: before, half of the useless long rules were called sure).
#[test]
fn what_the_market_gave_is_no_skill() {
    fn hold(b: &Bars, _: &[f64; 4]) -> Signals { Signals { dir: vec![1; b.t.len()], ..Default::default() } }
    let l = notes(&Candidate { signal: hold, ..cand(&[1.0]) }, &cand(&[1.0]).sets[0], "1d", &syms(1500), 0.001, 1).unwrap();
    let p: f64 = l[0].value.split('%').next().unwrap().parse().unwrap_or_else(|_| panic!("{}", l[0].value));
    assert!(p < 90.0, "{}", l[0].value);
}
