//! The two numbers about luck: against the worked example of the paper, and on made-up returns whose answer is known.
use at_lab::candidates::{Candidate, Set};
use at_lab::data::{build, Bars, Sym};
use at_lab::overfit::{edge, below, best_of, recent, notes, picked_by_luck, sure};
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
    let say = |c: &Candidate, n: usize| notes(c, &c.sets[0], "1d", &syms(n), 0.001).unwrap()[0].value.clone();
    let luck = |c: &Candidate, n: usize, tried: usize| edge(c, &c.sets[0], "1d", &syms(n), 0.001).unwrap().sure(tried);
    let pct = |s: &str| s.split('%').next().unwrap().parse::<f64>().unwrap_or_else(|_| panic!("{s}"));
    let one = cand(&[5.0]);
    let (first, many) = (luck(&one, 1500, 1).unwrap(), luck(&one, 1500, 1000).unwrap());
    assert!(first.2 == 0.0 && many.2 > 0.0 && first.0 > many.0 && first.1 == many.1, "{first:?} {many:?}");
    assert!(say(&one, 1500).contains("nothing was picked"));
    let two = say(&cand(&[5.0, 7.0, 11.0]), 1500);
    assert!(two.ends_with("(3 parameter sets)") && (0.0..=100.0).contains(&pct(&two)), "{two:?}");
    // sets that stop trading on different days are still compared over the same time
    fn early(b: &Bars, p: &[f64; 4]) -> Signals { Signals { dir: (0..b.t.len()).map(|i| i8::from(i % p[0] as usize == 0 && i < 600 * p[0] as usize / 5)).collect(), ..Default::default() } }
    let l = say(&Candidate { signal: early, ..cand(&[5.0, 7.0]) }, 1500);
    assert!(l.ends_with("(2 parameter sets)"), "{l:?}");
    // too little or nothing to say is not a number
    for l in [luck(&cand(&[5.0, 7.0]), 100, 3), luck(&cand(&[0.0]), 1500, 3)] { assert!(l.as_ref().unwrap_err().starts_with("unknown"), "{l:?}") }
}
/// Holding the market and nothing else is no skill, however much the market rose (M110.1: before, half of the useless long rules were called sure).
#[test]
fn what_the_market_gave_is_no_skill() {
    fn hold(b: &Bars, _: &[f64; 4]) -> Signals { Signals { dir: vec![1; b.t.len()], ..Default::default() } }
    let p = edge(&Candidate { signal: hold, ..cand(&[1.0]) }, &cand(&[1.0]).sets[0], "1d", &syms(1500), 0.001).unwrap().sure(1).unwrap().0;
    assert!(p < 0.9, "{p}");
}

/// Mean 0.1 with spread 1 over 401 days is twice its own error, and a normal value is below two in 97.7% of the draws. Only the days asked for count.
#[test]
fn the_recent_part_is_asked_alone() {
    let wave = |m: f64, n: usize| (0..n).map(move |i| m + [1.0, -1.0][i % 2]).collect::<Vec<f64>>();
    let sure = recent(&wave(0.1, 400), 400).unwrap();
    assert!((sure - 0.9771).abs() < 0.001, "{sure}");
    let over = [wave(0.5, 2000), wave(-0.1, 400)].concat();
    assert!(recent(&over, 400).unwrap() < 0.03 && recent(&over, 2400).unwrap() > 0.99, "an edge that is over shows in the last days only");
    assert_eq!((recent(&wave(0.1, 399), 400), recent(&[0.0; 400], 400), recent(&wave(0.1, 400), 0)), (None, None, None));      // too few days, capital that never moves, nothing asked: unknown
}

fn told(signal: fn(&Bars, &[f64; 4]) -> Signals, rules: Rules, syms: &[(String, Sym)]) -> Vec<(&'static str, String)> {
    let sets: &'static [Set] = Box::leak(vec![Set { name: "x", tf: "1d", p: [0.0; 4], rules }].into_boxed_slice());
    notes(&Candidate { id: "test", what: "", market: "", sets, signal }, &sets[0], "1d", syms, 0.001).unwrap().into_iter().map(|x| (x.name, x.value)).collect()
}
fn of<'a>(l: &'a [(&str, String)], name: &str) -> Option<&'a str> { l.iter().find(|x| x.0 == name).map(|x| &x.1[..]) }

/// A rule that knows the past by heart reads no bar of the future: only other dates and other prices show it.
#[test]
fn a_date_or_a_price_typed_in_is_named() {
    const TYPED: &str = "the past typed in";
    let plain = Rules { hold: 3, ..PLAIN };
    fn honest(b: &Bars, _: &[f64; 4]) -> Signals { Signals { dir: (0..b.t.len()).map(|i| i8::from(i > 20 && b.c[i] > b.c[i - 20..i].iter().sum::<f64>() / 20.0)).collect(), ..Default::default() } }
    fn year(b: &Bars, p: &[f64; 4]) -> Signals { let mut s = honest(b, p); for (d, t) in s.dir.iter_mut().zip(&b.t) { if (*t / DAY / 365.25) as i64 == 1 { *d = 0 } } s }
    fn level(b: &Bars, _: &[f64; 4]) -> Signals { Signals { dir: b.c.iter().map(|c| i8::from(*c < 150.0)).collect(), ..Default::default() } }
    fn late(b: &Bars, _: &[f64; 4]) -> Signals { let n = b.t.len(); Signals { dir: vec![0; n], exit: (0..n).map(|i| b.c[i] > 400.0).collect(), ..Default::default() } }
    fn stuck(b: &Bars, p: &[f64; 4]) -> Signals { let mut s = honest(b, p); if b.t[0] > 0.0 { s.stop = "no such day".into() } s }
    let x = syms(1500);
    let say = |f| of(&told(f, plain, &x), TYPED).unwrap().to_string();
    assert_eq!(say(honest), "prices × 4: the same · dates 78 weeks later: the same");
    let y = say(year);      // a year and a half later the days of 1970 are in 1971, the year it leaves out
    assert!(y.starts_with("prices × 4: the same · dates 78 weeks later: another decision on ") && y.ends_with("the first on 1970-01-22"), "{y}");
    let l = say(level);
    assert!(l.starts_with("prices × 4: another decision on ") && l.ends_with("the first on 1970-01-01 · dates 78 weeks later: the same"), "{l}");
    assert!(say(late).starts_with("prices × 4: another decision on "), "an exit counts too: {}", say(late));
    assert!(say(stuck).ends_with("dates 78 weeks later: unknown, A: no such day"), "{}", say(stuck));
}

/// Three coins bought on the same days are as many events as there are days.
#[test]
fn days_are_counted_not_trades() {
    fn twice(b: &Bars, _: &[f64; 4]) -> Signals { Signals { dir: (0..b.t.len()).map(|i| i8::from([100, 200, 300, 400].contains(&i))).collect(), ..Default::default() } }
    let one = syms(600).remove(0).1;
    let x: Vec<(String, Sym)> = ["A", "B", "C"].map(|n| (n.to_string(), one.clone())).into();
    let l = told(twice, Rules { hold: 3, ..PLAIN }, &x);
    let v = of(&l, "days instead of trades").unwrap();
    assert!(v.starts_with("12 trades opened on 4 days · "), "{v}");
    // the two best days hold six trades, so what is left is the sum of the other two days
    let mut r: Vec<f64> = [101usize, 201, 301, 401].map(|i| 300.0 * (one.path.o[i + 3] / one.path.o[i] - 1.0 - 0.001)).into();
    r.sort_by(|a, b| b.total_cmp(a));
    assert!(v.ends_with(&format!("{:+.1}% without the best two days (all {:+.1}%)", r[2] + r[3], r.iter().sum::<f64>())), "{v} {r:?}");
}

/// A take-profit at the very top of its bar is paid when it is touched and not when it must be traded through. No such line without a take-profit.
#[test]
fn a_take_profit_at_the_top_of_a_bar_is_named() {
    fn buy(b: &Bars, _: &[f64; 4]) -> Signals { Signals { dir: (0..b.t.len()).map(|i| i8::from(i % 10 == 0)).collect(), ..Default::default() } }
    fn script(b: &Bars, p: &[f64; 4]) -> Signals { Signals { inside: 1, ..buy(b, p) } }
    let mut b = Bars { tf: DAY, ..Default::default() };
    for i in 0..600 { let top = if i % 10 == 2 { 102.0 * (1.0 + 1e-9) } else { 100.5 }; b.t.push(i as f64 * DAY); b.o.push(100.0); b.h.push(top); b.l.push(99.5); b.c.push(if i % 2 == 0 { 100.1 } else { 99.9 }); b.v.push(1.0) }
    let x = vec![("A".to_string(), build(b, DAY, false, &[], "test".into()).unwrap())];
    let l = told(buy, Rules { hold: 5, take: 0.02, open_first: true, ..PLAIN }, &x);
    // 60 trades: +2% − 0.1% each when touched, 0% − 0.1% when not
    assert_eq!(of(&l, "take-profit traded through"), Some("-6.0% at 0.05% · -6.0% at 0.20% (touched +114.0%)"));
    assert_eq!(of(&told(buy, Rules { hold: 5, ..PLAIN }, &x), "take-profit traded through"), None);
    assert_eq!(of(&told(script, Rules { hold: 5, ..PLAIN }, &x), "take-profit traded through"), Some("unknown: the script fills its lines by itself"));
}

#[test]
fn no_trade_is_no_minus_zero() {
    fn none(b: &Bars, _: &[f64; 4]) -> Signals { Signals { dir: vec![0; b.t.len()], ..Default::default() } }
    let l = told(none, Rules { hold: 3, take: 0.02, open_first: true, ..PLAIN }, &syms(1500));
    assert_eq!(of(&l, "take-profit traded through"), Some("no trades"), "{l:?}");
}
/// Another set that refuses these bars (the calendar of a stock market on a coin) was not measured on them: it is left out. The set that is asked about must not refuse.
#[test]
fn a_set_that_refuses_the_bars_does_not_stop_the_others() {
    fn rule(b: &Bars, p: &[f64; 4]) -> Signals { if p[0] < 0.0 { Signals { stop: "another market".into(), ..Default::default() } } else { every(b, p) } }
    let (s, mut c, mut d) = (syms(1500), cand(&[7.0, 11.0]), cand(&[7.0, -1.0, 11.0]));
    (c.signal, d.signal) = (rule, rule);
    let sure = |c: &Candidate| edge(c, &c.sets[0], "1d", &s, 0.002).unwrap().sure(3).unwrap();
    assert_eq!(sure(&d), sure(&c));
    assert!(edge(&d, &d.sets[1], "1d", &s, 0.002).err().is_some_and(|e| e.contains("another market")));
}
