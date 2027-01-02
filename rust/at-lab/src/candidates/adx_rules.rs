//! Example: two ideas on ADX and RSI of 14. adx_rsi buys when a strong trend (ADX over 25) with RSI over 50 begins, with obv only while the volume counted by the close is above that of ten bars ago.
//! adx_fade goes against a close more than two deviations from its average while there is no trend (ADX under 20) and the RSI is at an end; out at the average, when the RSI is back in the middle, or after 21 bars.
use super::kit::side;
use super::{Candidate, Set};
use crate::data::Bars;
use crate::sim::{Rules, Signals, PLAIN};

const OUT: Rules = Rules { stop: 0.08, open_first: true, ..PLAIN };
const fn day(name: &'static str, obv: f64, average: f64, rules: Rules) -> Set { Set { name, tf: "1d", p: [0.0, obv, average, 0.0], rules } }
pub static IT: Candidate = Candidate { id: "adx_rules", what: "goes with a trend that gets strong, or fades a far close without one", market: "", signal, sets: &[
    day("adx_rsi_fixed", 0.0, 0.0, Rules { take: 0.20, ..OUT }), day("adx_rsi_ma", 0.0, 20.0, OUT), day("adx_rsi_obv_fixed", 10.0, 0.0, Rules { take: 0.20, ..OUT }), day("adx_rsi_obv_ma", 10.0, 20.0, OUT),
    Set { name: "adx_fade", tf: "2h", p: [1.0, 0.0, 0.0, 0.0], rules: Rules { hold: 21, ..OUT } },
] };

/// Wilder's average: starts with the plain mean of the first n, before that the first value.
fn wilder(x: &[f64], n: usize) -> Vec<f64> {
    if x.len() < n { return x.iter().map(|_| x[0]).collect() }
    let (a, mut e) = (1.0 / n as f64, x[..n].iter().sum::<f64>() / n as f64);
    (0..x.len()).map(|k| if k + 1 < n { x[0] } else { if k >= n { e = a * x[k] + (1.0 - a) * e } e }).collect()
}
fn adx(b: &Bars) -> Vec<f64> {
    let n = b.t.len();
    let sum = |f: &dyn Fn(usize) -> f64| wilder(&(0..n).map(|k| if k == 0 { 0.0 } else { f(k) }).collect::<Vec<_>>(), 14);
    let (up, down) = (|k: usize| b.h[k] - b.h[k - 1], |k: usize| b.l[k - 1] - b.l[k]);
    let range = sum(&|k| (b.h[k] - b.l[k]).max((b.h[k] - b.c[k - 1]).abs()).max((b.l[k] - b.c[k - 1]).abs()));
    let (plus, minus) = (sum(&|k| if up(k) > down(k) { up(k).max(0.0) } else { 0.0 }), sum(&|k| if down(k) > up(k) { down(k).max(0.0) } else { 0.0 }));
    wilder(&(0..n).map(|k| {
        let [p, m] = [plus[k], minus[k]].map(|x| if range[k] > 0.0 { 100.0 * x / range[k] } else { 0.0 });
        if p + m > 0.0 { 100.0 * (p - m).abs() / (p + m) } else { 0.0 }
    }).collect::<Vec<_>>(), 14)
}
fn rsi(c: &[f64]) -> Vec<f64> {
    let of = |s: f64| wilder(&(0..c.len()).map(|k| (s * (c[k] - c[k.saturating_sub(1)])).max(0.0)).collect::<Vec<_>>(), 14);
    of(1.0).iter().zip(of(-1.0)).map(|(u, d)| if d > 0.0 { 100.0 - 100.0 / (1.0 + u / d) } else if d == 0.0 { 100.0 } else { f64::NAN }).collect()
}
/// Mean and deviation of the last n, or of all so far while there are fewer. The mean is one running sum: a close that lies exactly on it then falls on one side only.
fn band(x: &[f64], n: usize) -> Vec<(f64, f64)> {
    let mut sum = 0.0;
    (0..x.len()).map(|k| { let w = &x[(k + 1).saturating_sub(n)..=k]; sum += if k < n { x[k] } else { x[k] - x[k - n] }; (sum / w.len() as f64, super::kit::sd(w, 0)) }).collect()
}

/// p = [0 goes with the trend · 1 fades, bars the volume count looks back (0 = not asked), out under the average of so many closes (0 = not)].
fn signal(b: &Bars, p: &[f64; 4]) -> Signals {
    let (n, c, a, r) = (b.t.len(), &b.c, adx(b), rsi(&b.c));
    // only when it begins to hold
    let starts = |on: &dyn Fn(usize) -> bool| -> Vec<bool> { (0..n).map(|k| on(k) && (k == 0 || !on(k - 1))).collect() };
    if p[0] == 1.0 {
        let m = band(c, 20);
        let (long, short) = (starts(&|k| a[k] < 20.0 && c[k] < m[k].0 - 2.0 * m[k].1 && r[k] < 30.0), starts(&|k| a[k] < 20.0 && c[k] > m[k].0 + 2.0 * m[k].1 && r[k] > 70.0));
        return Signals { dir: (0..n).map(|k| side(long[k], short[k])).collect(), exit: (0..n).map(|k| c[k] >= m[k].0 || r[k] >= 55.0).collect(), exit_short: (0..n).map(|k| c[k] <= m[k].0 || r[k] <= 45.0).collect(), ..Default::default() }
    }
    let count: Vec<f64> = (0..n).scan(0.0, |s, k| { let was = c[k.saturating_sub(1)]; if c[k] > was { *s += b.v[k] } else if c[k] < was { *s -= b.v[k] } Some(*s) }).collect();
    let (back, mean) = (p[1] as usize, super::kit::over(c, p[2].max(1.0) as usize, super::kit::mean));
    let long = starts(&|k| a[k] > 25.0 && r[k] > 50.0 && (back == 0 || k >= back && count[k] > count[k - back]));
    Signals { dir: long.iter().map(|x| i8::from(*x)).collect(), exit: (0..n).map(|k| p[2] > 0.0 && c[k] < mean[k]).collect(), ..Default::default() }
}
