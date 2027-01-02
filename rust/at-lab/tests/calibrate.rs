//! How often the judge is wrong (at_lab::calibrate): the tossed prices keep what they must keep, and a rule without an edge passes less often than one with it.
use at_lab::calibrate::{measure, toss, toss_in, Ask};
use at_lab::data::{build, Bars, Sym};

const DAY: f64 = 86400.0;
fn dice(i: u64) -> f64 { let z = (i + 7).wrapping_mul(0x9E37_79B9_7F4A_7C15); let z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9); ((z ^ (z >> 29)) >> 11) as f64 / (1u64 << 53) as f64 }
/// Daily bars from 2018-01-01 with quiet and wild months.
fn bars(n: u64) -> Bars {
    let (mut b, mut p) = (Bars { tf: DAY, tick: 0.01, ..Default::default() }, 1000.0f64);
    let cent = |x: f64| (x * 100.0).round() / 100.0;
    for i in 0..n { let (o, size) = (p, if (i / 30) % 3 == 0 { 0.08 } else { 0.03 }); p = cent(p * (1.0 + (dice(i) - 0.49) * size)); b.t.push((17_532 + i) as f64 * DAY); b.o.push(o); b.h.push(cent(o.max(p) * 1.004)); b.l.push(cent(o.min(p) * 0.996)); b.c.push(p); b.v.push(1.0) }
    b
}
fn moves(b: &Bars) -> Vec<f64> { b.c.windows(2).map(|w| (w[1] / w[0]).ln()).collect() }

#[test]
fn a_toss_keeps_the_size_of_every_move_and_the_rise() {
    let b = bars(1500);
    let mean = (b.c[1499] / b.c[0]).ln() / 1499.0;
    let t = toss(&b, 3, 0.0);
    let (x, y) = (moves(&b), moves(&t));
    assert!(x.iter().zip(&y).all(|(a, b)| ((a - mean).abs() - (b - mean).abs()).abs() < 1e-4));
    let turned = x.iter().zip(&y).filter(|(a, b)| (*a - mean) * (*b - mean) < 0.0).count();
    assert!((600..900).contains(&turned), "{turned}");
    assert!((0..1500).all(|i| t.h[i] >= t.o[i].max(t.c[i]) && t.l[i] <= t.o[i].min(t.c[i]) && t.l[i] > 0.0));
    assert!(t.c.iter().all(|c| ((c * 100.0).round() / 100.0 - c).abs() < 1e-9), "off the price steps");
    assert_eq!((&t.c, &t.t, &t.v), (&toss(&b, 3, 0.0).c, &b.t, &b.v));
    assert_ne!(t.c, toss(&b, 4, 0.0).c);
    // a planted trend makes a move likelier to be followed by one of the same direction
    let stay = |b: &Bars| { let m = moves(b); let a = m.iter().sum::<f64>() / m.len() as f64; m.windows(2).map(|w| (w[0] - a) * (w[1] - a)).sum::<f64>() / m.iter().map(|x| (x - a).powi(2)).sum::<f64>() };
    let mean = |trend: f64| (0..20).map(|s| stay(&toss(&b, s, trend))).sum::<f64>() / 20.0;
    assert!(mean(0.0).abs() < 0.03 && mean(0.5) > 0.12, "{} {}", mean(0.0), mean(0.5));
}

#[test]
fn chance_rarely_passes_and_an_edge_shows() {
    let real: Vec<(String, Sym)> = vec![("A".into(), build(bars(2300), DAY, false, &[], "test".into()).unwrap())];
    let ask = |workers: usize| Ask { data: "".into(), venue: "binance".into(), market: "spot".into(), target: "A".into(), tf: "1d".into(), rules: vec!["channel".into()], runs: 40, first: 0, workers, now: 0.0, plans: at_lab::checks::plans(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))).unwrap() };
    let md = measure(&ask(4), &real).unwrap();
    assert_eq!(md, measure(&ask(1), &real).unwrap(), "the same seeds, the same table");
    let row = |name: &str| -> Vec<f64> { md.lines().find(|l| l.starts_with(&format!("| {name} |"))).unwrap_or_else(|| panic!("{name}\n{md}")).split('|').skip(2).filter_map(|x| x.trim().trim_end_matches('%').parse().ok()).collect() };
    // columns: three rows without skill, then channel with a trend of 0 · 0.05 · 0.1 · 0.15 · 0.2 · 0.3, then an edge that died halfway, two years and one year before the end, and one in a single year
    let (luck, whole, new) = (row("placebo"), row("= before, with the last year"), row("= standard, with the last year"));
    assert_eq!(luck.len(), 13, "{md}");
    // the set in use (M111.3): useless rules stay out, a strong edge passes, one that is over passes less often than by the set before, and each of its checks can only take passes away
    assert!(new[..4].iter().all(|x| *x <= 5.0) && new[8] >= 25.0 && new[10] + new[11] < whole[10] + whole[11], "{new:?} {whole:?}");
    for n in ["better than luck", "still alive", "the closed last year", "= standard, before the last year"] { let r = row(n); assert!((0..13).all(|i| new[i] <= r[i]), "{n}: {new:?} {r:?}") }
    assert_ne!(md, measure(&Ask { first: 40, ..ask(4) }, &real).unwrap(), "other numbers, other draws");
    assert!(luck[..4].iter().all(|x| *x <= 20.0) && luck[8] >= 60.0, "{luck:?}");
    assert!(whole[..4].iter().all(|x| *x <= 5.0), "{whole:?}");
    for bad in [Ask { runs: 1, ..ask(1) }, Ask { rules: vec!["nobody".into()], ..ask(1) }, Ask { tf: "4h".into(), rules: vec![], ..ask(1) }] { assert!(measure(&bad, &real).is_err()) }
}

#[test]
fn a_trend_is_planted_only_where_it_is_asked_for() {
    let b = bars(1500);
    let (none, half, all) = (toss(&b, 5, 0.0), toss_in(&b, 5, 0.3, f64::MIN..b.t[750]), toss(&b, 5, 0.3));
    let same = |x: &Bars, y: &Bars, r: std::ops::Range<usize>| moves(x)[r.clone()].iter().zip(&moves(y)[r]).filter(|(a, b)| (*a - *b).abs() < 1e-4).count();
    assert_eq!((same(&half, &all, 0..749), same(&half, &none, 749..1499)), (749, 750));
    assert!(same(&half, &none, 0..749) < 20 && same(&half, &all, 749..1499) < 20);
}
