//! Sums over the last bars that several rules share. Before there are enough bars the answer is NaN, and no comparison with it holds. In a folder of its own: every file beside the candidates counts as one (build.rs of at-engines).

pub fn over(x: &[f64], n: usize, f: impl Fn(&[f64]) -> f64) -> Vec<f64> { (0..x.len()).map(|i| if i + 1 < n { f64::NAN } else { f(&x[i + 1 - n..=i]) }).collect() }
pub fn mean(w: &[f64]) -> f64 { w.iter().sum::<f64>() / w.len() as f64 }
/// Standard deviation; less = 1 divides by one less than the number of values.
pub fn sd(w: &[f64], less: usize) -> f64 { let m = mean(w); (w.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (w.len() - less) as f64).sqrt() }
pub fn top(w: &[f64]) -> f64 { w.iter().copied().fold(f64::MIN, f64::max) }
pub fn low(w: &[f64]) -> f64 { w.iter().copied().fold(f64::MAX, f64::min) }
/// The value k bars ago.
pub fn late(x: &[f64], k: usize) -> Vec<f64> { (0..x.len()).map(|i| if i < k { f64::NAN } else { x[i - k] }).collect() }
/// True ranges.
pub fn ranges(h: &[f64], l: &[f64], c: &[f64]) -> Vec<f64> { (0..c.len()).map(|i| if i == 0 { h[0] - l[0] } else { (h[i] - l[i]).max((h[i] - c[i - 1]).abs()).max((l[i] - c[i - 1]).abs()) }).collect() }
/// 1 when the first holds, -1 when the second does.
pub fn side(long: bool, short: bool) -> i8 { if long { 1 } else if short { -1 } else { 0 } }
/// Mean of the last n, added up the way pandas does (one running sum, with what rounding lost carried along): a close that lies exactly on its own average then falls on the same side as there.
pub fn running(x: &[f64], n: usize) -> Vec<f64> {
    let (mut sum, mut lost) = (0.0, [0.0; 2]);
    let mut add = |v: f64, k: usize| { let y = v - lost[k]; let t = sum + y; lost[k] = t - sum - y; sum = t; sum };
    (0..x.len()).map(|i| { if i >= n { add(-x[i - n], 1); } let s = add(x[i], 0); if i + 1 < n { f64::NAN } else { s / n as f64 } }).collect()
}
/// Exponential average: starts with the first value, a = weight of the newest.
pub fn ema(x: &[f64], a: f64) -> Vec<f64> { x.iter().enumerate().scan(0.0, |e, (i, x)| { *e = if i == 0 { *x } else { (1.0 - a) * *e + a * x }; Some(*e) }).collect() }
