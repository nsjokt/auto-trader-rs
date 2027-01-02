//! Example: fades the edge of a straight line through the last 100 closes. Buys in the lowest tenth of a channel of two deviations, sells short in the highest, where the line explains at least 30% of the closes; out in the middle.
use super::kit::{mean, side};
use super::{Candidate, Set};
use crate::data::Bars;
use crate::sim::{Signals, PLAIN};

pub static IT: Candidate = Candidate { id: "regression_channel", what: "fades the edge of a straight line through the last closes", market: "", signal, sets: &[Set { name: "2h", tf: "2h", p: [100.0, 2.0, 0.3, 0.0], rules: PLAIN }, Set { name: "4h", tf: "4h", p: [100.0, 2.0, 0.3, 0.0], rules: PLAIN }] };

/// Where the last close stands in the channel (0 = lower edge, 1 = upper), and how much of the closes the line explains.
fn place(y: &[f64], wide: f64) -> (f64, f64) {
    let (n, my) = (y.len() as f64, mean(y));
    let mx = (n - 1.0) / 2.0;
    let of = |f: &dyn Fn(f64, f64) -> f64| y.iter().enumerate().map(|(i, y)| f(i as f64 - mx, *y)).sum::<f64>();
    let slope = of(&|x, y| x * (y - my)) / of(&|x, _| x * x);
    let (off, all) = (of(&|x, y| (y - my - slope * x).powi(2)), of(&|_, y| (y - my).powi(2)));
    let s = (off / n).sqrt();
    if s == 0.0 { return (0.5, 0.0) }
    ((y[y.len() - 1] - (my + slope * mx - wide * s)) / (2.0 * wide * s + 1e-9), if all > 0.0 { 1.0 - off / all } else { 0.0 })
}
/// p = [closes, half the width in deviations, least share explained].
fn signal(b: &Bars, p: &[f64; 4]) -> Signals {
    let w = p[0] as usize;
    let at: Vec<(f64, f64)> = (0..b.t.len()).map(|k| if k < w { (f64::NAN, 0.0) } else { place(&b.c[k + 1 - w..=k], p[1]) }).collect();
    Signals { dir: at.iter().map(|(x, r)| if *r < p[2] { 0 } else { side(*x < 0.10, *x > 0.90) }).collect(), exit: at.iter().map(|x| x.0 >= 0.5).collect(), exit_short: at.iter().map(|x| x.0 <= 0.5).collect(), ..Default::default() }
}
