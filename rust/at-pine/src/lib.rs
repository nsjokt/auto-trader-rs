//! Pine 전략 실행 라이브러리(M89 §13) — scripts/pyne2rs.py 가 만든 코드(gen/)가 쓴다. 정답 = 같은 Python 생성물을 PyneCore 로 돌린 판단표.
//! 수는 전부 f64(Pine int 도 — 2^53 까지 정확), na = NaN. 닫힌 봉만 다룬다(형성 중 봉 되돌리기 없음).
//! 새 길(M104.3): `at-pine convert` = convert(원문 → Rust) · rt·ta·broker(그 생성물의 실행 바탕). Hist·Cx·Security below serve the operating generated file (private part).
pub mod broker;
pub mod convert;
pub mod drive;
pub mod play;
pub mod plugins;
/// Code generated from a private strategy's Pine spec (M107.2) — present in the operating repository only; build.rs sets `cfg(private)` when the folder is there.
#[cfg(private)]
#[path = "private/mod.rs"]
pub mod gen;
pub mod rt;
pub mod ta;

pub const EPS: f64 = 1e-10;              // Pine 비교 여유(PyneCore core/pine_compare.EPSILON) — 정확히 1e-10 차이는 같음
#[inline] pub fn lt(a: f64, b: f64) -> bool { -EPS > a - b }
#[inline] pub fn gt(a: f64, b: f64) -> bool { EPS < a - b }
#[inline] pub fn le(a: f64, b: f64) -> bool { EPS >= a - b }
#[inline] pub fn ge(a: f64, b: f64) -> bool { -EPS <= a - b }
#[inline] pub fn eq(a: f64, b: f64) -> bool { let d = a - b; (-EPS..=EPS).contains(&d) }
#[inline] pub fn ne(a: f64, b: f64) -> bool { let d = a - b; (EPS < d || -EPS > d) && a.is_finite() && b.is_finite() }
/// math.max·min: 하나라도 na 면 na.
#[inline] pub fn max(v: &[f64]) -> f64 { v.iter().skip(1).fold(v[0], |m, &x| if m.is_nan() || x.is_nan() { f64::NAN } else if x > m { x } else { m }) }
#[inline] pub fn min(v: &[f64]) -> f64 { v.iter().skip(1).fold(v[0], |m, &x| if m.is_nan() || x.is_nan() { f64::NAN } else if x < m { x } else { m }) }
#[inline] pub fn sqrt(x: f64) -> f64 { if x < 0.0 { f64::NAN } else { x.sqrt() } }

/// range(a, b, step) — 끝 제외(Python), step 0 은 변환기가 만들지 않는다.
pub fn range(a: f64, b: f64, step: f64) -> impl Iterator<Item = f64> {
    let n = if step > 0.0 { ((b - a) / step).ceil() } else { ((a - b) / -step).ceil() }.max(0.0) as usize;
    (0..n).map(move |i| a + step * i as f64)
}
/// Pine `for i = a to b by step`: 끝 포함, a > b 면 거꾸로, na 면 안 돈다.
pub fn pine_range(a: f64, b: f64, step: f64) -> impl Iterator<Item = f64> {
    let (n, s) = if a.is_nan() || b.is_nan() { (0, 1.0) } else {
        let st = step.trunc().abs().max(1.0);
        ((((b.trunc() - a.trunc()).abs() / st).floor() as usize) + 1, if a <= b { st } else { -st })
    };
    let a = a.trunc();
    (0..n).map(move |i| a + s * i as f64)
}

/// 시리즈 과거 값(고정 크기). at(1) = 직전 봉. 저장된 것보다 오래된 봉 = na, 크기를 넘는 참조 = 멈춤(조용히 틀린 값을 주지 않는다).
pub struct Hist { v: Vec<f64>, n: usize }
pub const MAX_BACK: usize = 1024;
impl Default for Hist { fn default() -> Self { Hist { v: vec![f64::NAN; MAX_BACK], n: 0 } } }
impl Hist {
    #[inline] pub fn push(&mut self, x: f64) { self.v[self.n % MAX_BACK] = x; self.n += 1; }
    #[inline] pub fn at(&self, k: f64) -> f64 {
        let k = k as usize;
        assert!((1..=MAX_BACK).contains(&k), "series reference [{k}] outside 1 to {MAX_BACK}");
        if k > self.n { f64::NAN } else { self.v[(self.n - k) % MAX_BACK] }
    }
    /// x[k] — k = 0 이면 지금 값.
    #[inline] pub fn get(&self, now: f64, k: f64) -> f64 { if k == 0.0 { now } else { self.at(k) } }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bar { pub t: f64, pub o: f64, pub h: f64, pub l: f64, pub c: f64, pub v: f64 }      // t = 봉 시작(UTC ms)

/// 봉 하나를 볼 때의 환경: 지금 봉 + 원 시리즈의 과거.
pub struct Cx { pub b: Bar, pub bar_index: f64, pub step_ms: f64, pub open: Hist, pub high: Hist, pub low: Hist, pub close: Hist, pub volume: Hist }
impl Cx {
    pub fn new(step_ms: f64) -> Self { Cx { b: Bar::default(), bar_index: -1.0, step_ms, open: Hist::default(), high: Hist::default(), low: Hist::default(), close: Hist::default(), volume: Hist::default() } }
    /// 다음 봉으로(직전 봉을 과거로).
    pub fn next(&mut self, b: Bar) {
        if self.bar_index >= 0.0 { let p = self.b; self.open.push(p.o); self.high.push(p.h); self.low.push(p.l); self.close.push(p.c); self.volume.push(p.v); }
        self.b = b;
        self.bar_index += 1.0;
    }
}

/// request.security(다른 종목, lookahead_off): 차트 봉이 닫힐 때까지 닫힌 보조 봉만 차례로 계산하고 마지막 값을 준다.
pub struct Security<const N: usize> { cx: Cx, bars: Vec<Bar>, next: usize, last: [f64; N] }
impl<const N: usize> Security<N> {
    pub fn new(step_ms: f64) -> Self { Security { cx: Cx::new(step_ms), bars: vec![], next: 0, last: [f64::NAN; N] } }
    pub fn feed(&mut self, b: &[Bar]) { self.bars.extend_from_slice(b) }
    pub fn eval(&mut self, chart_close: f64, mut f: impl FnMut(&Cx) -> [f64; N]) -> [f64; N] {
        while self.next < self.bars.len() && self.bars[self.next].t + self.cx.step_ms <= chart_close {
            self.cx.next(self.bars[self.next]);
            self.next += 1;
            self.last = f(&self.cx);
        }
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const N: f64 = f64::NAN;
    const I: f64 = f64::INFINITY;

    #[test]
    fn comparisons() {
        // 차이가 정확히 1e-10 = 같음(0 과 비교하면 반올림이 안 낀다)
        assert!(!gt(1e-10, 0.0) && !lt(-1e-10, 0.0) && ge(-1e-10, 0.0) && le(1e-10, 0.0) && eq(1e-10, 0.0) && eq(-1e-10, 0.0) && !ne(1e-10, 0.0) && !ne(-1e-10, 0.0));
        assert!(gt(1.1e-10, 0.0) && lt(-1.1e-10, 0.0) && !ge(-1.1e-10, 0.0) && !le(1.1e-10, 0.0) && !eq(1.1e-10, 0.0) && ne(1.1e-10, 0.0) && ne(-1.1e-10, 0.0));
        for f in [lt, gt, le, ge, eq, ne] { assert!(!f(N, 1.0) && !f(1.0, N) && !f(N, N)) }
        assert!(gt(I, 1e300) && lt(-I, I) && !eq(I, I) && !ne(I, 1.0) && !ge(I, I) && ne(1.7e308, -1.7e308));
    }

    #[test]
    fn math_and_ranges() {
        assert!(max(&[1.0, N, 3.0]).is_nan() && max(&[N, 1.0]).is_nan() && min(&[1.0, N]).is_nan() && sqrt(-1.0).is_nan());
        assert_eq!((max(&[1.0, 3.0, 2.0]), min(&[2.0, 1.0, 3.0])), (3.0, 1.0));
        let v = |i: Box<dyn Iterator<Item = f64>>| i.collect::<Vec<_>>();
        assert_eq!(v(Box::new(range(3.0, -1.0, -1.0))), [3.0, 2.0, 1.0, 0.0]);
        assert_eq!(v(Box::new(range(0.0, 5.0, 2.0))), [0.0, 2.0, 4.0]);
        assert_eq!(v(Box::new(range(2.0, 2.0, 1.0))), [0.0; 0]);
        assert_eq!(v(Box::new(pine_range(1.0, 3.0, 1.0))), [1.0, 2.0, 3.0]);
        assert_eq!(v(Box::new(pine_range(3.0, 1.0, 1.0))), [3.0, 2.0, 1.0]);
        assert_eq!(v(Box::new(pine_range(1.0, 4.0, 2.0))), [1.0, 3.0]);
        assert_eq!(v(Box::new(pine_range(N, 4.0, 1.0))), [0.0; 0]);
    }

    #[test]
    fn history_wraps_and_refuses_out_of_range() {
        let mut h = Hist::default();
        assert!(h.at(1.0).is_nan());
        for i in 0..MAX_BACK + 5 { h.push(i as f64) }
        assert_eq!((h.at(1.0), h.at(MAX_BACK as f64), h.get(7.0, 0.0)), ((MAX_BACK + 4) as f64, 5.0, 7.0));
        assert!(std::panic::catch_unwind(|| h.at((MAX_BACK + 1) as f64)).is_err());
    }

    #[test]
    fn first_bar_has_no_past() {
        let mut c = Cx::new(1.0);
        c.next(Bar { c: 5.0, ..Default::default() });
        assert!(c.close.at(1.0).is_nan() && c.bar_index == 0.0);
        c.next(Bar::default());
        assert_eq!((c.close.at(1.0), c.bar_index), (5.0, 1.0));
    }

    #[test]
    fn security_sees_only_closed_bars() {
        let mut s = Security::<1>::new(100.0);
        s.feed(&[0.0, 100.0, 200.0].map(|t| Bar { t, c: t, ..Default::default() }));
        let mut f = |close: f64| s.eval(close, |cx| [cx.b.c])[0];
        assert!(f(99.0).is_nan());
        assert_eq!((f(100.0), f(199.0), f(300.0)), (0.0, 0.0, 200.0));
    }
}
