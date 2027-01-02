//! A table: one row per hour, one column per coin, NaN = nothing there. Its words mean what they meant in the research code of the archive branch (pandas), so that a rule can be moved line by line:
//! a window with a gap in it has no value, a comparison with nothing is false, and a table of one column stands for every coin.
use std::ops::{Add, BitAnd, BitOr, Div, Mul, Neg, Sub};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Tab { pub n: usize, pub m: usize, v: Arc<Vec<f64>> }

/// What can stand on the right of a sign: a table or a number.
pub trait Arg { fn at(&self, i: usize, c: usize) -> f64; fn cols(&self) -> usize { 1 } fn rows(&self) -> Option<usize> { None } }
impl Arg for f64 { fn at(&self, _: usize, _: usize) -> f64 { *self } }
impl Arg for Tab { fn at(&self, i: usize, c: usize) -> f64 { self.v[if self.m == 1 { i } else { c * self.n + i }] } fn cols(&self) -> usize { self.m } fn rows(&self) -> Option<usize> { Some(self.n) } }
impl Arg for &Tab { fn at(&self, i: usize, c: usize) -> f64 { (**self).at(i, c) } fn cols(&self) -> usize { self.m } fn rows(&self) -> Option<usize> { Some(self.n) } }

pub fn max(a: f64, b: f64) -> f64 { if a.is_nan() || b.is_nan() { f64::NAN } else { a.max(b) } }
pub fn min(a: f64, b: f64) -> f64 { if a.is_nan() || b.is_nan() { f64::NAN } else { a.min(b) } }
pub fn sign(x: f64) -> f64 { if x == 0.0 { 0.0 } else { x.signum() } }
fn bit(x: bool) -> f64 { f64::from(u8::from(x)) }

impl Tab {
    pub fn new(n: usize, m: usize, v: Vec<f64>) -> Tab { assert_eq!(v.len(), n * m, "a table of {n} rows and {m} columns"); Tab { n, m, v: Arc::new(v) } }
    pub fn none(n: usize, m: usize) -> Tab { Tab::new(n, m, vec![f64::NAN; n * m]) }
    pub fn col(&self, c: usize) -> &[f64] { &self.v[c * self.n..(c + 1) * self.n] }
    /// One coin for all.
    pub fn only(&self, c: usize) -> Tab { Tab::new(self.n, 1, self.col(c).to_vec()) }
    pub fn pick(&self, cols: &[usize]) -> Tab { Tab::new(self.n, cols.len(), cols.iter().flat_map(|c| self.col(*c).iter().copied()).collect()) }
    pub fn map(&self, f: impl Fn(f64) -> f64) -> Tab { Tab::new(self.n, self.m, self.v.iter().map(|x| f(*x)).collect()) }
    pub fn zip(&self, b: impl Arg, f: impl Fn(f64, f64) -> f64) -> Tab {
        assert!(b.rows().is_none_or(|n| n == self.n) && (self.m == b.cols() || self.m == 1 || b.cols() == 1), "tables of another size");
        let m = self.m.max(b.cols());
        Tab::new(self.n, m, (0..m).flat_map(|c| (0..self.n).map(move |i| (i, c))).map(|(i, c)| f(self.at(i, c), b.at(i, c))).collect())
    }
    /// Column by column: values → values of the same length.
    fn each(&self, f: impl Fn(&[f64]) -> Vec<f64>) -> Tab { Tab::new(self.n, self.m, (0..self.m).flat_map(|c| f(self.col(c))).collect()) }
    /// Row by row over the coins that have a value → one column.
    fn across(&self, f: impl Fn(Vec<f64>) -> f64) -> Tab { Tab::new(self.n, 1, (0..self.n).map(|i| f((0..self.m).map(|c| self.at(i, c)).filter(|x| !x.is_nan()).collect())).collect()) }

    pub fn gt(&self, b: impl Arg) -> Tab { self.zip(b, |a, b| bit(a > b)) }
    pub fn ge(&self, b: impl Arg) -> Tab { self.zip(b, |a, b| bit(a >= b)) }
    pub fn lt(&self, b: impl Arg) -> Tab { self.zip(b, |a, b| bit(a < b)) }
    pub fn le(&self, b: impl Arg) -> Tab { self.zip(b, |a, b| bit(a <= b)) }
    pub fn eq(&self, b: impl Arg) -> Tab { self.zip(b, |a, b| bit(a == b)) }
    pub fn max(&self, b: impl Arg) -> Tab { self.zip(b, max) }
    pub fn min(&self, b: impl Arg) -> Tab { self.zip(b, min) }
    pub fn abs(&self) -> Tab { self.map(f64::abs) }
    pub fn ln(&self) -> Tab { self.map(f64::ln) }
    pub fn sqrt(&self) -> Tab { self.map(f64::sqrt) }
    pub fn sign(&self) -> Tab { self.map(sign) }
    pub fn known(&self) -> Tab { self.map(|x| bit(!x.is_nan())) }
    /// The value where the condition holds, other elsewhere.
    pub fn only_if(&self, cond: &Tab, other: f64) -> Tab { self.zip(cond, |a, c| if c == 1.0 { a } else { other }) }

    pub fn shift(&self, k: usize) -> Tab { self.each(|x| (0..x.len()).map(|i| if i < k { f64::NAN } else { x[i - k] }).collect()) }
    /// Keeps the last value for up to k rows.
    pub fn fill(&self, k: usize) -> Tab {
        self.each(|x| { let mut last = (f64::NAN, 0); x.iter().map(|v| { last = if v.is_nan() { (last.0, last.1 + 1) } else { (*v, 0) }; if last.1 > k { f64::NAN } else { last.0 } }).collect() })
    }
    pub fn sum(&self, w: usize) -> Tab { self.each(|x| sums(x, w, w, false)) }
    pub fn mean(&self, w: usize) -> Tab { self.each(|x| sums(x, w, w, true)) }
    pub fn mean_of(&self, w: usize, least: usize) -> Tab { self.each(|x| sums(x, w, least, true)) }
    pub fn var(&self, w: usize) -> Tab { self.each(|x| spreads(x, w, w, 1)) }
    pub fn var_all(&self, w: usize) -> Tab { self.each(|x| spreads(x, w, w, 0)) }
    pub fn std(&self, w: usize) -> Tab { self.var(w).sqrt() }
    pub fn std_of(&self, w: usize, least: usize) -> Tab { self.each(|x| spreads(x, w, least, 1)).sqrt() }
    pub fn highest(&self, w: usize) -> Tab { self.each(|x| (0..x.len()).map(|i| if i + 1 < w { f64::NAN } else { x[i + 1 - w..=i].iter().copied().fold(f64::NEG_INFINITY, max) }).collect()) }
    pub fn lowest(&self, w: usize) -> Tab { self.each(|x| (0..x.len()).map(|i| if i + 1 < w { f64::NAN } else { x[i + 1 - w..=i].iter().copied().fold(f64::INFINITY, min) }).collect()) }
    pub fn median(&self, w: usize) -> Tab { self.quantile(w, w, 0.5) }
    /// Value below which the share q of the last w rows lies (straight line between neighbours), from `least` values on.
    pub fn quantile(&self, w: usize, least: usize, q: f64) -> Tab {
        self.each(|x| {
            let mut s: Vec<f64> = vec![];
            (0..x.len()).map(|i| {
                if i >= w && !x[i - w].is_nan() { s.remove(s.partition_point(|y| *y < x[i - w])); }
                if !x[i].is_nan() { s.insert(s.partition_point(|y| *y < x[i]), x[i]) }
                if s.len() < least.max(1) { f64::NAN } else { part(&s, q) }
            }).collect()
        })
    }

    pub fn row_count(&self) -> Tab { self.across(|x| x.len() as f64) }
    pub fn row_sum(&self) -> Tab { self.across(|x| x.iter().sum()) }
    pub fn row_mean(&self) -> Tab { self.across(|x| if x.is_empty() { f64::NAN } else { x.iter().sum::<f64>() / x.len() as f64 }) }
    pub fn row_std(&self) -> Tab { self.across(|x| { let n = x.len() as f64; let m = x.iter().sum::<f64>() / n; if n < 2.0 { f64::NAN } else { (x.iter().map(|v| (v - m) * (v - m)).sum::<f64>() / (n - 1.0)).sqrt() } }) }
    pub fn row_quantile(&self, q: f64) -> Tab { self.across(|mut x| { x.sort_by(f64::total_cmp); if x.is_empty() { f64::NAN } else { part(&x, q) } }) }
    pub fn row_median(&self) -> Tab { self.row_quantile(0.5) }
    /// Among the three highest coins of its row (equal ones share the average place).
    pub fn top3(&self) -> Tab { self.place(|x, y| y > x) }
    pub fn bottom3(&self) -> Tab { self.place(|x, y| y < x) }
    fn place(&self, ahead: impl Fn(f64, f64) -> bool) -> Tab {
        let mut out = vec![0.0; self.n * self.m];
        for i in 0..self.n { for c in 0..self.m {
            let x = self.at(i, c);
            if x.is_nan() { continue }
            let (mut before, mut same) = (0.0, 0.0);
            for d in 0..self.m { let y = self.at(i, d); if ahead(x, y) { before += 1.0 } else if y == x { same += 1.0 } }
            out[c * self.n + i] = bit(before + (same + 1.0) / 2.0 <= 3.0);
        } }
        Tab::new(self.n, self.m, out)
    }

    /// Bars of k rows: each group of k rows becomes one, by f over its values that are there.
    pub fn group(&self, k: usize, f: impl Fn(&[f64]) -> f64) -> Tab {
        assert_eq!(self.n % k, 0, "the table does not end with a full bar of {k}");
        Tab::new(self.n / k, self.m, (0..self.m).flat_map(|c| self.col(c).chunks(k).map(|g| { let g: Vec<f64> = g.iter().copied().filter(|x| !x.is_nan()).collect(); if g.is_empty() { f64::NAN } else { f(&g) } }).collect::<Vec<_>>()).collect())
    }
    /// Back from bars of k rows: the value stands on the last row of its bar, where it is known.
    pub fn spread(&self, k: usize) -> Tab { Tab::new(self.n * k, self.m, (0..self.m).flat_map(|c| self.col(c).iter().flat_map(|x| (0..k).map(move |j| if j + 1 == k { *x } else { f64::NAN })).collect::<Vec<_>>()).collect()) }
}

/// Of sorted values.
fn part(s: &[f64], q: f64) -> f64 { let at = q * (s.len() - 1) as f64; let i = at as usize; if i + 1 >= s.len() { s[i] } else { s[i] + (s[i + 1] - s[i]) * (at - i as f64) } }

/// Running sum or mean with the rounding carried along; equal values give that value exactly.
fn sums(x: &[f64], w: usize, least: usize, mean: bool) -> Vec<f64> {
    let (mut sum, mut add, mut del, mut n, mut neg, mut same, mut prev) = (0.0, 0.0, 0.0, 0usize, 0usize, 0usize, f64::NAN);
    (0..x.len()).map(|i| {
        if i >= w && !x[i - w].is_nan() { let y = -x[i - w] - del; let t = sum + y; del = t - sum - y; sum = t; n -= 1; neg -= usize::from(x[i - w] < 0.0) }
        if !x[i].is_nan() { let y = x[i] - add; let t = sum + y; add = t - sum - y; sum = t; n += 1; neg += usize::from(x[i] < 0.0); same = if x[i] == prev { same + 1 } else { 1 }; prev = x[i] }
        if n < least.max(1) { return f64::NAN }
        if same >= n { return if mean { prev } else { prev * n as f64 } }
        if !mean { return sum }
        let m = sum / n as f64;
        if neg == 0 && m < 0.0 || neg == n && m > 0.0 { 0.0 } else { m }
    }).collect()
}
/// Running variance (Welford, the rounding carried along); less = 1 for a sample, 0 for all.
fn spreads(x: &[f64], w: usize, least: usize, less: usize) -> Vec<f64> {
    let (mut mean, mut sq, mut add, mut del, mut n, mut same, mut prev) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0usize, 0usize, f64::NAN);
    (0..x.len()).map(|i| {
        if i >= w && !x[i - w].is_nan() {
            let v = x[i - w];
            n -= 1;
            if n > 0 { let before = mean - del; let y = v - del; let t = y - mean; del = t + mean - y; mean -= t / n as f64; sq -= (v - before) * (v - mean) } else { (mean, sq) = (0.0, 0.0) }
        }
        if !x[i].is_nan() {
            let v = x[i];
            n += 1;
            same = if v == prev { same + 1 } else { 1 };
            prev = v;
            let before = mean - add; let y = v - add; let t = y - mean; add = t + mean - y; mean += t / n as f64; sq += (v - before) * (v - mean);
        }
        if n < least || n <= less { f64::NAN } else if n == 1 || same >= n { 0.0 } else { (sq / (n - less) as f64).max(0.0) }
    }).collect()
}

macro_rules! sign_of { ($($t:ident $f:ident $x:expr;)*) => { $(
    impl<R: Arg> $t<R> for Tab { type Output = Tab; fn $f(self, b: R) -> Tab { self.zip(b, $x) } }
    impl<R: Arg> $t<R> for &Tab { type Output = Tab; fn $f(self, b: R) -> Tab { self.zip(b, $x) } }
)* } }
sign_of! { Add add |a, b| a + b; Sub sub |a, b| a - b; Mul mul |a, b| a * b; Div div |a, b| a / b; BitAnd bitand |a, b| bit(a == 1.0 && b == 1.0); BitOr bitor |a, b| bit(a == 1.0 || b == 1.0); }
impl Mul<Tab> for f64 { type Output = Tab; fn mul(self, b: Tab) -> Tab { b.map(|x| self * x) } }
impl Mul<&Tab> for f64 { type Output = Tab; fn mul(self, b: &Tab) -> Tab { b.map(|x| self * x) } }
impl Sub<Tab> for f64 { type Output = Tab; fn sub(self, b: Tab) -> Tab { b.map(|x| self - x) } }
impl Neg for Tab { type Output = Tab; fn neg(self) -> Tab { self.map(|x| -x) } }
impl Neg for &Tab { type Output = Tab; fn neg(self) -> Tab { self.map(|x| -x) } }

#[cfg(test)]
mod tests {
    use super::*;
    fn one(x: &[f64]) -> Tab { Tab::new(x.len(), 1, x.to_vec()) }
    fn same(a: &Tab, b: &[f64]) { let a = a.col(0); assert!(a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.is_nan() && y.is_nan() || (x - y).abs() < 1e-12), "{a:?} vs {b:?}") }
    const N: f64 = f64::NAN;

    #[test]
    fn a_gap_empties_the_windows_it_is_in() {
        let x = one(&[1.0, 2.0, N, 4.0, 6.0, 5.0]);
        same(&x.sum(2), &[N, 3.0, N, N, 10.0, 11.0]);
        same(&x.mean_of(3, 2), &[N, 1.5, 1.5, 3.0, 5.0, 5.0]);
        same(&x.highest(2), &[N, 2.0, N, N, 6.0, 6.0]);
        same(&x.lowest(2), &[N, 1.0, N, N, 4.0, 5.0]);
        same(&x.median(2), &[N, 1.5, N, N, 5.0, 5.5]);
        same(&x.var(2), &[N, 0.5, N, N, 2.0, 0.5]);
        same(&x.var_all(2), &[N, 0.25, N, N, 1.0, 0.25]);
        same(&x.quantile(4, 2, 0.25), &[N, 1.25, 1.25, 1.5, 3.0, 4.5]);
        same(&x.shift(1).fill(1), &[N, 1.0, 2.0, 2.0, 4.0, 6.0]);
        same(&one(&[1.0, N, N, N]).fill(2), &[1.0, 1.0, 1.0, N]);
        same(&one(&[0.1; 5]).var(3), &[N, N, 0.0, 0.0, 0.0]);
        same(&x.gt(1.5), &[0.0, 1.0, 0.0, 1.0, 1.0, 1.0]);
        same(&x.max(3.0), &[3.0, 3.0, N, 4.0, 6.0, 5.0]);
    }
    #[test]
    fn across_the_coins_of_a_row() {
        let t = Tab::new(2, 5, vec![1.0, N, 2.0, 5.0, 3.0, 5.0, 4.0, 1.0, 4.0, 2.0]);      // rows 1 2 3 4 4 and – 5 5 1 2
        let row = |t: &Tab, i: usize| -> Vec<f64> { (0..5).map(|c| t.at(i, c)).collect() };
        assert_eq!((row(&t.top3(), 0), row(&t.top3(), 1)), (vec![0.0, 0.0, 1.0, 1.0, 1.0], vec![0.0, 1.0, 1.0, 0.0, 1.0]));
        assert_eq!(row(&t.bottom3(), 0), [1.0, 1.0, 1.0, 0.0, 0.0]);
        same(&t.row_median(), &[3.0, 3.5]);
        same(&t.row_count(), &[5.0, 4.0]);
        same(&t.row_mean(), &[2.8, 3.25]);
        same(&t.row_quantile(0.9), &[4.0, 5.0]);
        assert_eq!(row(&(&t - t.only(0)), 0), [0.0, 1.0, 2.0, 3.0, 3.0]);
        same(&one(&[1.0, 4.0, N, N, 2.0, 3.0]).group(2, |g| g.iter().sum()).spread(2), &[N, 5.0, N, N, N, 5.0]);
    }
}
