//! Example: a fall of three standard deviations with a low RSI and twice the usual volume, bought and held until the average of 20 days is reached again.
use super::kit::{ema, late, mean, over, sd};
use super::{Candidate, Set};
use crate::data::Bars;
use crate::sim::{Rules, Signals, PLAIN};

pub static IT: Candidate = Candidate { id: "deep_dip", what: "a fall of three deviations on high volume, until the average is back", market: "", signal, sets: &[
    Set { name: "any_market", tf: "1d", p: [3.0, 25.0, 2.0, 0.0], rules: Rules { hold: 20, stop: 0.12, ..PLAIN } },
] };
/// RSI of 14 with Wilder's averages started at the first change; no value for the first 14 bars, nor without a single fall.
fn rsi(c: &[f64]) -> Vec<f64> {
    let d: Vec<f64> = c.windows(2).map(|w| w[1] - w[0]).collect();
    let side = |s: f64| ema(&d.iter().map(|x| (s * x).max(0.0)).collect::<Vec<_>>(), 1.0 / 14.0);
    let r = side(1.0).into_iter().zip(side(-1.0)).enumerate().map(|(i, (u, d))| if i < 13 || d == 0.0 { f64::NAN } else { 100.0 - 100.0 / (1.0 + u / d) });
    std::iter::once(f64::NAN).chain(r).take(c.len()).collect()
}

/// p = [deviations below the average, RSI below, times the usual volume].
fn signal(b: &Bars, p: &[f64; 4]) -> Signals {
    let (c, m, s, r, v) = (&b.c, over(&b.c, 20, mean), over(&b.c, 20, |x| sd(x, 1)), rsi(&b.c), late(&over(&b.v, 20, mean), 1));
    let known = |k: usize| s[k] > 0.0 && !r[k].is_nan() && !v[k].is_nan();
    let dir = (0..c.len()).map(|k| i8::from(known(k) && c[k] < m[k] - p[0] * s[k] && r[k] < p[1] && b.v[k] / v[k] > p[2])).collect();
    Signals { dir, exit: (0..c.len()).map(|k| known(k) && c[k] >= m[k]).collect(), ..Default::default() }
}
