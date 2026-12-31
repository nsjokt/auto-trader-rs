//! ta.* of Pine — one struct for each call site (only the bars on which that site was called pile up). The meaning was compared with TradingView exports (results/lab/pine/).
//! Window = the last n values that are not na. Sums and averages roll as in TV (Roll), the rest looks at the window anew on every bar (window of 200 × 30,000 bars = some ms).
use crate::rt::*;
use crate::EPS;

const KEEP: usize = 20_000;
fn int(n: f64, what: &str) -> usize { let n = n.trunc(); assert!(n >= 1.0 && n <= KEEP as f64, "length {n} of {what}"); n as usize }

/// The past without the na values.
#[derive(Default)]
pub struct Win { v: Vec<f64>, bar: Vec<f64> }
impl Win {
    fn put(&mut self, x: f64) { if !x.is_nan() { if self.v.len() >= 2 * KEEP { self.v.drain(..KEEP); } self.v.push(x) } }
    fn put_at(&mut self, x: f64, bar: f64) { if !x.is_nan() { if self.v.len() >= 2 * KEEP { self.v.drain(..KEEP); self.bar.drain(..KEEP); } self.v.push(x); self.bar.push(bar) } }
    fn tail(&self, n: usize) -> Option<&[f64]> { self.v.len().checked_sub(n).map(|a| &self.v[a..]) }
    fn sum(&self, n: usize) -> f64 { self.tail(n).map_or(NAN, |w| w.iter().sum()) }
}
/// A past where na takes a place too (functions that count bars).
#[derive(Default)]
pub struct Raw { v: Vec<f64> }
impl Raw {
    fn put(&mut self, x: f64) { if self.v.len() >= 2 * KEEP { self.v.drain(..KEEP); } self.v.push(x) }
    fn back(&self, k: usize) -> f64 { if k < self.v.len() { self.v[self.v.len() - 1 - k] } else { NAN } }
    fn tail(&self, n: usize) -> Option<&[f64]> { self.v.len().checked_sub(n).map(|a| &self.v[a..]).filter(|w| w.iter().all(|x| !x.is_nan())) }
}

/// A rolling sum: takes off the value that leaves, adds the new one and collects the rounding error apart (Neumaier). It has to follow TV down to the last digit for comparisons between equal values (pivots) to come out right.
#[derive(Default)]
struct Roll { w: Win, n: usize, s: f64, c: f64 }
impl Roll {
    fn add(&mut self, x: f64) { let t = self.s + x; self.c += if self.s.abs() >= x.abs() { (self.s - t) + x } else { (x - t) + self.s }; self.s = t }
    fn f(&mut self, x: f64, n: usize) -> f64 {
        if x.is_nan() { return NAN }
        self.w.put(x);
        let len = self.w.v.len();
        if self.n == n && (self.s + self.c).is_finite() {
            if len > n { self.add(-self.w.v[len - 1 - n]) }
            self.add(x);
        } else {
            (self.n, self.s, self.c) = (n, 0.0, 0.0);
            for i in len.saturating_sub(n)..len { self.add(self.w.v[i]) }
        }
        if len < n { NAN } else { self.s + self.c }
    }
}
#[derive(Default)] pub struct Sum(Roll);
impl Sum { pub fn f(&mut self, x: f64, n: f64) -> f64 { self.0.f(x, int(n, "math.sum")) } }
#[derive(Default)] pub struct Sma(Roll);
impl Sma { pub fn f(&mut self, x: f64, n: f64) -> f64 { let n = int(n, "ta.sma"); self.0.f(x, n) / n as f64 } }
#[derive(Default)] pub struct Ema { w: Sma, e: Option<f64> }
impl Ema {
    fn step(&mut self, x: f64, n: f64, go: impl Fn(f64, f64) -> f64) -> f64 {
        int(n, "ta.ema·rma");
        if x.is_nan() { return NAN }
        match self.e { Some(e) => { let e = go(e, n.trunc()); self.e = Some(e); e } None => { let e = self.w.f(x, n); if !e.is_nan() { self.e = Some(e); self.w = Sma::default() } e } }
    }
    pub fn f(&mut self, x: f64, n: f64) -> f64 { self.step(x, n, |e, n| e + 2.0 / (n + 1.0) * (x - e)) }
}
#[derive(Default)] pub struct Rma(Ema);
impl Rma { pub fn f(&mut self, x: f64, n: f64) -> f64 { self.0.step(x, n, |e, n| (e * (n - 1.0) + x) / n) } }
#[derive(Default)] pub struct Wma(Win);
impl Wma {
    pub fn f(&mut self, x: f64, n: f64) -> f64 {
        let n = int(n, "ta.wma");
        self.0.put(x);
        if x.is_nan() { return NAN }
        self.0.tail(n).map_or(NAN, |w| w.iter().enumerate().map(|(i, y)| y * (i + 1) as f64).sum::<f64>() / (n * (n + 1)) as f64 * 2.0)
    }
}
#[derive(Default)] pub struct Hma(Wma, Wma, Wma);
impl Hma { pub fn f(&mut self, x: f64, n: f64) -> f64 { let n = n.trunc(); let r = 2.0 * self.0.f(x, (n / 2.0).trunc().max(1.0)) - self.1.f(x, n); self.2.f(r, n.sqrt().floor()) } }
#[derive(Default)] pub struct Vwma(Win, Win);
impl Vwma { pub fn f(&mut self, x: f64, vol: f64, n: f64) -> f64 { let n = int(n, "ta.vwma"); self.0.put(x * vol); self.1.put(vol); self.0.sum(n) / self.1.sum(n) } }
#[derive(Default)] pub struct Swma(Raw);
impl Swma { pub fn f(&mut self, x: f64) -> f64 { self.0.put(x); (self.0.back(3) + 2.0 * self.0.back(2) + 2.0 * self.0.back(1) + x) / 6.0 } }
#[derive(Default)] pub struct Alma(Raw);
impl Alma {
    pub fn f(&mut self, x: f64, n: f64, off: f64, sigma: f64, floor: bool) -> f64 {
        let n = int(n, "ta.alma");
        self.0.put(x);
        let (m, s) = (off * (n as f64 - 1.0), n as f64 / sigma);
        let m = if floor { m.floor() } else { m };
        self.0.tail(n).map_or(NAN, |w| { let k = |i: usize| (-(i as f64 - m) * (i as f64 - m) / (2.0 * s * s)).exp(); w.iter().enumerate().map(|(i, y)| y * k(i)).sum::<f64>() / (0..n).map(k).sum::<f64>() })
    }
}
#[derive(Default)] pub struct Linreg(Raw);
impl Linreg {
    pub fn f(&mut self, x: f64, n: f64, off: f64) -> f64 {
        let n = int(n, "ta.linreg");
        self.0.put(x);
        let Some(w) = self.0.tail(n) else { return NAN };
        if n == 1 { return w[0] }
        let k = n as f64;
        let (sx, sxx) = (k * (k - 1.0) / 2.0, k * (k - 1.0) * (2.0 * k - 1.0) / 6.0);
        let (sy, sxy) = w.iter().enumerate().fold((0.0, 0.0), |a, (i, y)| (a.0 + y, a.1 + y * i as f64));
        let b = (k * sxy - sx * sy) / (k * sxx - sx * sx);
        (sy - b * sx) / k + b * (k - 1.0 - off.trunc())
    }
}
#[derive(Default)] pub struct Variance(Win);
impl Variance {
    pub fn f(&mut self, x: f64, n: f64, biased: bool) -> f64 {
        let n = int(n, "ta.variance");
        self.0.put(x);
        let Some(w) = self.0.tail(n) else { return NAN };
        if !biased && n == 1 { return NAN }
        let m = w.iter().sum::<f64>() / n as f64;
        w.iter().map(|y| (y - m) * (y - m)).sum::<f64>() / if biased { n as f64 } else { n as f64 - 1.0 }
    }
}
#[derive(Default)] pub struct Stdev(Variance);
impl Stdev { pub fn f(&mut self, x: f64, n: f64, biased: bool) -> f64 { self.0.f(x, n, biased).sqrt() } }
#[derive(Default)] pub struct Dev(Win);
impl Dev { pub fn f(&mut self, x: f64, n: f64) -> f64 { let n = int(n, "ta.dev"); self.0.put(x); self.0.tail(n).map_or(NAN, |w| { let m = w.iter().sum::<f64>() / n as f64; w.iter().map(|y| (y - m).abs()).sum::<f64>() / n as f64 }) } }
#[derive(Default)] pub struct Cci(Sma, Dev);
impl Cci { pub fn f(&mut self, x: f64, n: f64) -> f64 { let (m, d) = (self.0.f(x, n), self.1.f(x, n)); (x - m) / (0.015 * d) } }

/// highest and lowest (d = 1, -1). Window = the last n values that are not na; na until the bar number reaches n-1.
#[derive(Default)] pub struct Ext(Win);
impl Ext {
    fn both(&mut self, x: f64, n: f64, d: f64, bar: f64) -> (f64, f64) {
        let n = int(n, "ta.highest·lowest");
        self.0.put_at(x, bar);
        if bar < n as f64 - 1.0 || self.0.v.is_empty() { return (NAN, NAN) }
        let a = self.0.v.len().saturating_sub(n);
        let mut k = self.0.v.len() - 1;
        for j in (a..k).rev() { if (self.0.v[j] - self.0.v[k]) * d > 0.0 { k = j } }
        (self.0.v[k], self.0.bar[k] - bar)
    }
    pub fn f(&mut self, x: f64, n: f64, d: f64, bar: f64) -> f64 { self.both(x, n, d, bar).0 }
    pub fn bars(&mut self, x: f64, n: f64, d: f64, bar: f64) -> f64 { self.both(x, n, d, bar).1 }
}
/// pivothigh and pivotlow: the r bars on the right must not exceed it (nor equal it), the l bars on the left may equal it.
#[derive(Default)] pub struct Pivot(Raw);
impl Pivot {
    pub fn f(&mut self, x: f64, l: f64, r: f64, d: f64) -> f64 {
        let (l, r) = (l.trunc(), r.trunc());
        assert!(l >= 0.0 && r >= 0.0, "bar counts {l} and {r} of ta.pivot");
        let (l, r) = (l as usize, r as usize);
        self.0.put(x);
        let Some(w) = self.0.tail(l + r + 1) else { return NAN };
        let p = w[l];
        if w[..l].iter().all(|y| (y - p) * d <= 0.0) && w[l + 1..].iter().all(|y| (y - p) * d < 0.0) { p } else { NAN }
    }
}
#[derive(Default)] pub struct Change(Raw);
impl Change {
    pub fn f(&mut self, x: f64, n: f64) -> f64 { let n = int(n, "ta.change"); self.0.put(x); x - self.0.back(n) }
    pub fn roc(&mut self, x: f64, n: f64) -> f64 { let n = int(n, "ta.roc"); self.0.put(x); let p = self.0.back(n); 100.0 * (x - p) / p }
    pub fn flag(&mut self, x: bool, n: f64) -> bool { let n = int(n, "ta.change"); let x = f64::from(x); self.0.put(x); let p = self.0.back(n); !p.is_nan() && p != x }
}
#[derive(Default)] pub struct Cross { le: bool, ge: bool, side: i8 }
impl Cross {
    pub fn over(&mut self, a: f64, b: f64) -> bool { if a.is_nan() || b.is_nan() { return false } let r = a > b && self.le; self.le = a <= b; r }
    pub fn under(&mut self, a: f64, b: f64) -> bool { if a.is_nan() || b.is_nan() { return false } let r = a < b && self.ge; self.ge = a >= b; r }
    pub fn any(&mut self, a: f64, b: f64) -> bool { if a.is_nan() || b.is_nan() { return false } let r = self.side < 0 && a > b || self.side > 0 && a < b; if a != b { self.side = if a > b { 1 } else { -1 } } r }
}
#[derive(Default)] pub struct Since(Option<f64>);
impl Since { pub fn f(&mut self, c: bool) -> f64 { self.0 = if c { Some(0.0) } else { self.0.map(|x| x + 1.0) }; self.0.unwrap_or(NAN) } }
/// valuewhen — the value on the bars where the condition was true (na counts as one time too).
pub struct When<A>(Vec<A>);
impl<A> Default for When<A> { fn default() -> Self { When(vec![]) } }
impl<A: Na> When<A> { pub fn f(&mut self, c: bool, x: A, k: f64) -> A { let k = k.trunc(); assert!(k >= 0.0, "occurrence {k} of ta.valuewhen"); if c { if self.0.len() >= 2 * KEEP { self.0.drain(..KEEP); } self.0.push(x) } self.0.len().checked_sub(k as usize + 1).map_or_else(A::na, |i| self.0[i].clone()) } }
/// rising(d = 1)·falling(-1).
#[derive(Default)] pub struct Mono { last: Option<f64>, n: f64 }
impl Mono { pub fn f(&mut self, x: f64, n: f64, d: f64) -> bool { let n = int(n, "ta.rising·falling"); let Some(p) = self.last.filter(|p| !p.is_nan()) else { self.last = Some(x); return false }; self.n = if (x - p) * d > EPS { self.n + 1.0 } else { 0.0 }; self.last = Some(x); self.n >= n as f64 } }
#[derive(Default)] pub struct Cum(f64);
impl Cum { pub fn f(&mut self, x: f64) -> f64 { if !x.is_nan() { self.0 += x } self.0 } }
/// Highest or lowest since the beginning.
#[derive(Default)] pub struct Peak(Option<f64>);
impl Peak { pub fn f(&mut self, x: f64, d: f64) -> f64 { if !x.is_nan() && self.0.is_none_or(|p| (x - p) * d > 0.0) { self.0 = Some(x) } self.0.unwrap_or(NAN) } }
#[derive(Default)] pub struct Fix(Option<f64>);
impl Fix { pub fn f(&mut self, x: f64) -> f64 { if !na(x) { self.0 = Some(x) } self.0.unwrap_or(NAN) } }

/// True range. Without a bar before, high − low only when first is set.
pub fn tr(cx: &Cx, first: bool) -> f64 { let (b, p) = (cx.b, cx.at(1.0).c); if p.is_nan() { if first { b.h - b.l } else { NAN } } else { (b.h - b.l).max((b.h - p).abs()).max((b.l - p).abs()) } }
pub fn tr_at(cx: &Cx, k: f64) -> f64 { let (b, p) = (cx.at(k), cx.at(k + 1.0).c); if p.is_nan() { NAN } else { (b.h - b.l).max((b.h - p).abs()).max((b.l - p).abs()) } }
#[derive(Default)] pub struct Rsi { p: Option<f64>, u: Rma, d: Rma }
impl Rsi {
    pub fn f(&mut self, x: f64, n: f64) -> f64 {
        if x.is_nan() { return NAN }
        let Some(p) = self.p.replace(x) else { return NAN };
        let (u, d) = (self.u.f((x - p).max(0.0), n), self.d.f((p - x).max(0.0), n));
        if d <= EPS { 100.0 } else if u <= EPS { 0.0 } else { 100.0 - 100.0 / (1.0 + u / d) }
    }
}
#[derive(Default)] pub struct Mfi { c: Change, u: Win, d: Win }
impl Mfi {
    pub fn f(&mut self, x: f64, vol: f64, n: f64) -> f64 {
        let k = int(n, "ta.mfi");
        if x.is_nan() { return NAN }
        let c = self.c.f(x, 1.0);
        self.u.put(vol * if c <= EPS { 0.0 } else { x });
        self.d.put(vol * if c >= -EPS { 0.0 } else { x });
        let (u, d) = (self.u.sum(k), self.d.sum(k));
        if u.is_nan() { NAN } else if d.abs() <= EPS { 100.0 } else { 100.0 - 100.0 / (1.0 + u / d) }
    }
}
#[derive(Default)] pub struct Cmo { c: Change, u: Win, d: Win }
impl Cmo {
    pub fn f(&mut self, x: f64, n: f64) -> f64 {
        let (k, m) = (int(n, "ta.cmo"), self.c.f(x, 1.0));
        if m.is_nan() { return NAN }
        let up = m >= -EPS;
        self.u.put(if up { m } else { 0.0 });
        self.d.put(if up { 0.0 } else { -m });
        let (u, d) = (self.u.sum(k), self.d.sum(k));
        100.0 * (u - d) / (u + d)
    }
}
#[derive(Default)] pub struct Stoch(Ext, Ext);
impl Stoch { pub fn f(&mut self, x: f64, h: f64, l: f64, n: f64, bar: f64) -> f64 { let (h, l) = (self.0.f(h, n, 1.0, bar), self.1.f(l, n, -1.0, bar)); 100.0 * (x - l) / (h - l) } }
#[derive(Default)] pub struct Wpr(Ext, Ext);
impl Wpr { pub fn f(&mut self, cx: &Cx, n: f64) -> f64 { let (h, l) = (self.0.f(cx.b.h, n, 1.0, cx.bar_index), self.1.f(cx.b.l, n, -1.0, cx.bar_index)); 100.0 * (cx.b.c - h) / (h - l) } }
#[derive(Default)] pub struct Macd(Ema, Ema, Ema);
impl Macd { pub fn f(&mut self, x: f64, a: f64, b: f64, s: f64) -> (f64, f64, f64) { let m = self.0.f(x, a) - self.1.f(x, b); let g = self.2.f(m, s); (m, g, m - g) } }
#[derive(Default)] pub struct Tsi { c: Change, a: Ema, b: Ema, p: Ema, q: Ema }
impl Tsi { pub fn f(&mut self, x: f64, short: f64, long: f64) -> f64 { let m = self.c.f(x, 1.0); let (u, v) = (self.a.f(m, long), self.b.f(m.abs(), long)); self.p.f(u, short) / self.q.f(v, short) } }
#[derive(Default)] pub struct Cog(Win);
impl Cog { pub fn f(&mut self, x: f64, n: f64) -> f64 { let n = int(n, "ta.cog"); self.0.put(x); self.0.tail(n).map_or(NAN, |w| -w.iter().rev().enumerate().map(|(i, y)| y * (i + 1) as f64).sum::<f64>() / w.iter().sum::<f64>()) } }
#[derive(Default)] pub struct Bb(Sma, Stdev);
impl Bb {
    pub fn f(&mut self, x: f64, n: f64, m: f64) -> (f64, f64, f64) { let (b, d) = (self.0.f(x, n), m * self.1.f(x, n, true)); (b, b + d, b - d) }
    pub fn width(&mut self, x: f64, n: f64, m: f64) -> f64 { let (b, u, l) = self.f(x, n, m); (u - l) / b * 100.0 }
}
#[derive(Default)] pub struct Kc(Ema, Ema);
impl Kc {
    pub fn f(&mut self, cx: &Cx, x: f64, n: f64, m: f64, range: bool) -> (f64, f64, f64) { let b = self.0.f(x, n); let r = self.1.f(if range { tr(cx, false) } else { cx.b.h - cx.b.l }, n) * m; (b, b + r, b - r) }
    pub fn width(&mut self, cx: &Cx, x: f64, n: f64, m: f64, range: bool) -> f64 { let (b, u, l) = self.f(cx, x, n, m, range); (u - l) / b }
}
#[derive(Default)] pub struct Dmi(Rma, Rma, Rma, Rma);
impl Dmi {
    pub fn f(&mut self, cx: &Cx, n: f64, s: f64) -> (f64, f64, f64) {
        let (p, b) = (cx.at(1.0), cx.b);
        let (up, dn) = (b.h - p.h, p.l - b.l);
        let a = self.0.f(tr(cx, false), n);
        let pick = |x: f64, y: f64| if x.is_nan() || y.is_nan() { NAN } else if x - y > EPS && x > EPS { x } else { 0.0 };
        let (p, m) = (self.1.f(pick(up, dn), n), self.2.f(pick(dn, up), n));
        if a.is_nan() || p.is_nan() || a == 0.0 { return (NAN, NAN, NAN) }
        let (p, m) = (100.0 * p / a, 100.0 * m / a);
        let t = p + m;
        (p, m, 100.0 * self.3.f((p - m).abs() / if t == 0.0 { 1.0 } else { t }, s))
    }
}
#[derive(Default)] pub struct Atr(Rma);
impl Atr { pub fn f(&mut self, cx: &Cx, n: f64) -> f64 { self.0.f(tr(cx, true), n) } }
#[derive(Default)] pub struct Supertrend { a: Atr, k: Option<f64>, lo: f64, up: f64, line: f64 }
impl Supertrend {
    /// (line, direction 1 = down · -1 = up). The multiplier of the first call is kept (as TradingView does).
    pub fn f(&mut self, cx: &Cx, k: f64, n: f64) -> (f64, f64) {
        let first = self.k.is_none();
        let k = *self.k.get_or_insert(k);
        let (a, p) = (self.a.f(cx, n), cx.at(1.0).c);
        let (mut up, mut lo) = (cx.b.hl2() + k * a, cx.b.hl2() - k * a);
        if !(lo > self.lo || p < self.lo) { lo = self.lo }
        if !(up < self.up || p > self.up) { up = self.up }
        let d = if first || cx.bar_index < n { 1.0 } else if self.line == self.up { if cx.b.c > up { -1.0 } else { 1.0 } } else if cx.b.c < lo { 1.0 } else { -1.0 };
        let line = if d < 0.0 { lo } else { up };
        self.line = line;
        (self.lo, self.up) = (nz(lo, 0.0), nz(up, 0.0));
        (line, d)
    }
}
#[derive(Default)] pub struct Sar { r: f64, ep: f64, af: f64, long: bool, on: bool }
impl Sar {
    pub fn f(&mut self, cx: &Cx, start: f64, inc: f64, top: f64) -> f64 {
        let (b, p, q) = (cx.b, cx.at(1.0), cx.at(2.0));
        if cx.bar_index < 1.0 { return NAN }
        let mut fresh = false;
        if cx.bar_index == 1.0 { self.on = true; fresh = true; self.long = b.c - p.c > EPS; (self.ep, self.r) = if self.long { (b.h, p.l) } else { (b.l, p.h) }; self.af = start }
        if !self.on { return NAN }      // not called on bar 1 = na to the end (TradingView)
        self.r += self.af * (self.ep - self.r);
        if self.long && self.r - b.l > EPS { fresh = true; self.long = false; self.r = b.h.max(self.ep); self.ep = b.l; self.af = start }
        else if !self.long && b.h - self.r > EPS { fresh = true; self.long = true; self.r = b.l.min(self.ep); self.ep = b.h; self.af = start }
        if !fresh && (if self.long { b.h - self.ep } else { self.ep - b.l }) > EPS { self.ep = if self.long { b.h } else { b.l }; self.af = (self.af + inc).min(top) }
        self.r = if self.long { self.r.min(p.l).min(q.l) } else { self.r.max(p.h).max(q.h) };      // f64::min and max leave out na (q before bar 2)
        self.r
    }
}
#[derive(Default)] pub struct Corr(Raw, Raw);
impl Corr {
    pub fn f(&mut self, x: f64, y: f64, n: f64) -> f64 {
        let n = int(n, "ta.correlation");
        self.0.put(x); self.1.put(y);
        let (Some(a), Some(b)) = (self.0.tail(n), self.1.tail(n)) else { return NAN };
        let k = n as f64;
        let (ma, mb) = (a.iter().sum::<f64>() / k, b.iter().sum::<f64>() / k);
        let (sab, sa, sb) = a.iter().zip(b).fold((0.0, 0.0, 0.0), |s, (x, y)| (s.0 + (x - ma) * (y - mb), s.1 + (x - ma) * (x - ma), s.2 + (y - mb) * (y - mb)));
        if (sab / k).abs() <= EPS { return 0.0 }
        sab / (sa * sb).sqrt()
    }
}
#[derive(Default)] pub struct Rank(Raw);
impl Rank {
    pub fn percent(&mut self, x: f64, n: f64) -> f64 { let n = int(n, "ta.percentrank"); self.0.put(x); self.0.tail(n + 1).map_or(NAN, |w| 100.0 * w[..n].iter().filter(|y| **y <= x).count() as f64 / n as f64) }
    fn sorted(&mut self, x: f64, n: f64) -> Option<Vec<f64>> { let n = int(n, "ta.percentile·median"); self.0.put(x); let mut w = self.0.tail(n)?.to_vec(); w.sort_by(f64::total_cmp); Some(w) }
    pub fn linear(&mut self, x: f64, n: f64, p: f64) -> f64 { self.sorted(x, n).map_or(NAN, |w| pct_linear(&w, p)) }
    pub fn nearest(&mut self, x: f64, n: f64, p: f64) -> f64 { self.sorted(x, n).map_or(NAN, |w| pct_nearest(&w, p)) }
    pub fn median(&mut self, x: f64, n: f64) -> f64 { self.sorted(x, n).map_or(NAN, |w| { let k = w.len(); if k % 2 == 1 { w[k / 2] } else { (w[k / 2 - 1] + w[k / 2]) / 2.0 } }) }
    /// The most frequent value, the smaller one on a tie.
    pub fn mode(&mut self, x: f64, n: f64) -> f64 { self.sorted(x, n).map_or(NAN, |w| { let (mut best, mut n) = (w[0], 0); for y in &w { let c = w.iter().filter(|z| *z == y).count(); if c > n { (best, n) = (*y, c) } } best }) }
}
/// Volume-weighted average price. Counts anew on a bar where the anchor is true.
#[derive(Default)] pub struct Vwap { pv: f64, v: f64, on: bool }
impl Vwap {
    pub fn f(&mut self, cx: &Cx, x: f64, anchor: bool) -> f64 {
        if x.is_nan() { return NAN }
        if anchor { (self.pv, self.v, self.on) = (0.0, 0.0, true) }
        if !self.on { return NAN }
        self.pv += x * cx.b.v; self.v += cx.b.v;
        self.pv / self.v
    }
    pub fn day(&mut self, cx: &Cx, x: f64) -> f64 { let a = cx.bar_index == 0.0 || tf_change(cx, "1D"); self.f(cx, x, a) }
}
/// ta.obv.
#[derive(Default)] pub struct Obv(f64);
impl Obv { pub fn f(&mut self, cx: &Cx) -> f64 { let p = cx.at(1.0).c; if p.is_nan() { return NAN } self.0 += sign(cx.b.c - p) * cx.b.v; self.0 } }
