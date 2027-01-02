//! The example candidates in Rust (docs/EXAMPLES.md): each one acts on ordinary bars, none sees the future, and a few are checked by hand.
use at_lab::candidates::find;
use at_lab::data::Bars;
use at_lab::judge::looks_ahead;

const DAY: f64 = 86400.0;
const IDS: [&str; 10] = ["mr_bands", "heikin", "adx_rules", "regression_channel", "dip_to_average", "pivot_lines", "volume_divergence", "funding_jump", "calendar_days", "deep_dip"];

/// Bars of a made-up coin from 2021-01-01 on: a walk with quiet and wild stretches, a surge of volume and a fall now and then, funding that changes sign.
fn walk(tf: f64, n: usize) -> Bars {
    let mut x = 7u64;
    let mut dice = || { x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407); (x >> 33) as f64 / (1u64 << 31) as f64 };
    let (mut b, mut p) = (Bars { tf, ..Default::default() }, 1000.0);
    for k in 0..n {
        let (crash, calm) = (k % 97 == 96, k / 60 % 2 == 0);
        let c = p * if crash { 0.80 } else { 1.0 + (dice() - 0.48) * if calm { 0.01 } else { 0.06 } };
        b.t.push(1_609_459_200.0 + k as f64 * tf);
        b.o.push(p); b.c.push(c);
        b.h.push(p.max(c) * (1.0 + 0.004 * dice().powi(3))); b.l.push(p.min(c) * (1.0 - 0.004 * dice().powi(3)));
        b.v.push((100.0 + 50.0 * dice()) * if crash { 5.0 } else { 1.0 });
        b.rate.push((dice() - 0.4) * 0.0004);
        p = c;
    }
    b
}

#[test]
fn every_example_acts_and_none_sees_the_future() {
    for id in IDS {
        let (c, mut acted) = (find(id).unwrap_or_else(|| panic!("{id} is not in the list")), 0);
        for s in c.sets {
            let tf = match s.tf { "1h" => 3600.0, "2h" => 7200.0, "4h" => 14400.0, "8h" => 28800.0, _ => DAY };
            let b = walk(tf, 1500);
            let g = (c.signal)(&b, &s.p);
            if !g.stop.is_empty() { assert_eq!(id, "calendar_days", "{} refused: {}", s.name, g.stop); continue }      // the calendar of a stock market on bars of every day
            acted += g.dir.iter().filter(|d| **d != 0).count();
            assert_eq!(looks_ahead(c.signal, &b, &s.p, 4), (0, None), "{id} {}", s.name);
        }
        println!("{id}: {acted}");
        assert!(acted > 0 || id == "volume_divergence", "{id} never acts");      // too rare for a walk: by hand below
    }
}

fn flat(tf: f64, n: usize, t0: f64) -> Bars { Bars { tf, t: (0..n).map(|k| t0 + k as f64 * tf).collect(), o: vec![100.0; n], h: vec![101.0; n], l: vec![99.0; n], c: vec![100.0; n], v: vec![10.0; n], rate: vec![0.0001; n], ..Default::default() } }
fn on(b: &Bars, id: &str, set: &str) -> Vec<(usize, i8)> {
    let c = find(id).unwrap();
    (c.signal)(b, &c.sets.iter().find(|s| s.name == set).unwrap().p).dir.into_iter().enumerate().filter(|x| x.1 != 0).collect()
}

/// Funding of 0.01% is 10.95% a year: half more is a jump, a little less than half more is none; a jump up that stays below zero means short.
#[test]
fn funding_jump_by_hand() {
    let mut b = flat(28800.0, 10, 0.0);
    b.rate[3..].fill(0.00016); b.rate[5..].fill(0.00023); b.rate[7..].fill(-0.0004); b.rate[8..].fill(-0.0001);
    assert_eq!(on(&b, "funding_jump", "base"), [(3, 1), (8, -1)]);
}
/// The days from the 28th to the 3rd: decided on the 27th, in at the open of the 28th. January to March 2021.
#[test]
fn turn_of_the_month_by_hand() {
    let b = flat(DAY, 75, 1_609_459_200.0);
    assert_eq!(on(&b, "calendar_days", "month_turn_coin"), [(26, 1), (57, 1)]);
    let c = find("calendar_days").unwrap();
    let out: Vec<usize> = (c.signal)(&b, &c.sets.iter().find(|s| s.name == "month_turn_coin").unwrap().p).exit.iter().enumerate().filter(|x| *x.1).map(|x| x.0).collect();
    assert_eq!(out, [2, 33, 61]);      // the 3rd of each month
    assert!(!(c.signal)(&b, &c.sets[0].p).stop.is_empty(), "the calendar of New York was taken for a coin");
}
/// Three new highs in a row, each on less volume than the high before: the third one counts. With as much volume as before there is nothing.
#[test]
fn volume_divergence_by_hand() {
    let mut b = flat(DAY, 130, 0.0);
    for (k, (c, v)) in [(110, (101.0, 9.0)), (115, (102.0, 8.0)), (120, (103.0, 7.0))] { (b.c[k], b.v[k]) = (c, v) }
    assert_eq!(on(&b, "volume_divergence", "win100").first(), Some(&(120, 1)));
    b.v[120] = 8.0;
    assert_eq!(on(&b, "volume_divergence", "win100"), []);
}
/// A fall far below the average counts on heavy volume only.
#[test]
fn deep_dip_by_hand() {
    let mut b = flat(DAY, 60, 0.0);
    for k in 0..60 { b.c[k] += (k % 2) as f64 }
    (b.c[50], b.v[50]) = (80.0, 30.0);
    assert_eq!(on(&b, "deep_dip", "any_market"), [(50, 1)]);
    b.v[50] = 15.0;
    assert_eq!(on(&b, "deep_dip", "any_market"), []);
}
