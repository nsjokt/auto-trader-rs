//! What the code made by `at-pine convert` runs on: past of a series, chart, higher timeframes, arrays, text, time.
//! Numbers = f64 (na = NaN), na of a bool = false, a text once made is used for good (same text = same place). Nothing here touches files, network or commands.
//! An error while running (outside an array, an na object) stops as in Pine (panic) — run catches it and returns an Err.
pub use crate::{eq, ge, gt, le, lt, max, min, ne, pine_range, sqrt, Bar};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

pub type S = &'static str;
pub const NA_S: S = "\u{0}na";
pub const NAN: f64 = f64::NAN;
/// na(x): infinity is na too (Pine). In comparisons infinity stays infinity.
#[inline] pub fn na(x: f64) -> bool { !x.is_finite() }
#[inline] pub fn nz(x: f64, y: f64) -> f64 { if na(x) { y } else { x } }

pub fn intern(s: &str) -> S {
    thread_local!(static T: RefCell<HashSet<S>> = RefCell::new(HashSet::new()));
    T.with(|t| { let mut t = t.borrow_mut(); if let Some(x) = t.get(s) { return *x } let x: S = Box::leak(s.to_string().into_boxed_str()); t.insert(x); x })
}

/// The na of each type.
pub trait Na: Clone { fn na() -> Self; fn is_na(&self) -> bool; fn same(&self, o: &Self) -> bool; }
impl Na for f64 { fn na() -> f64 { NAN } fn is_na(&self) -> bool { na(*self) } fn same(&self, o: &f64) -> bool { eq(*self, *o) } }
impl Na for bool { fn na() -> bool { false } fn is_na(&self) -> bool { false } fn same(&self, o: &bool) -> bool { self == o } }
impl Na for S { fn na() -> S { NA_S } fn is_na(&self) -> bool { *self == NA_S } fn same(&self, o: &S) -> bool { self == o } }
impl Na for Bar { fn na() -> Bar { Bar { t: NAN, o: NAN, h: NAN, l: NAN, c: NAN, v: NAN } } fn is_na(&self) -> bool { self.t.is_nan() } fn same(&self, o: &Bar) -> bool { self == o } }

/// The farthest bar back one can go. Beyond it, it stops (does not silently give na).
pub const DEEP: usize = 20_000;
/// The past of a series — one cell per bar. A bar on which it was not called has no cell (a function inside a condition); putting again on the same bar corrects that cell.
pub struct Ser<A> { v: Vec<A>, bar: f64, cut: bool }
impl<A> Default for Ser<A> { fn default() -> Self { Ser { v: vec![], bar: -1.0, cut: false } } }
impl<A: Na> Ser<A> {
    pub fn put(&mut self, bar: f64, x: A) {
        if self.bar == bar && !self.v.is_empty() { *self.v.last_mut().expect("not empty") = x; return }
        if self.v.len() >= 2 * DEEP { self.v.drain(..DEEP); self.cut = true }
        self.v.push(x);
        self.bar = bar;
    }
    /// The value k bars ago. now = the present value (k = 0).
    pub fn at(&self, bar: f64, now: impl FnOnce() -> A, k: f64) -> A {
        if k.is_infinite() { return A::na() }
        let k = if k.is_nan() { 0.0 } else { k.trunc() };       // TV: x[na] = x[0]
        assert!(k >= 0.0, "history reference [{k}] — negative");
        if k == 0.0 { return now() }
        let k = k as usize + usize::from(self.bar == bar);
        if k <= self.v.len() { return self.v[self.v.len() - k].clone() }
        assert!(!self.cut, "history reference beyond {DEEP} bars");
        A::na()
    }
    /// Stores the value and looks k bars back (the past of an expression).
    pub fn step(&mut self, bar: f64, x: A, k: f64) -> A { let r = self.at(bar, || x.clone(), k); self.put(bar, x); r }
}
/// The bars on which the function of one call site was called. Inside a function, [k] of an outer var is not k bars ago on the chart but the bar on which this site was called k times ago.
#[derive(Default)]
pub struct Seen { bars: Ser<f64>, pub all: bool }
impl Seen {
    pub fn enter(&mut self, bar: f64) { if !self.all { self.bars.put(bar, bar) } }
    /// How many bars back is the bar of the call k times ago (when there were not that many calls, an endlessly far bar = na).
    pub fn back(&self, bar: f64, k: f64) -> f64 { if self.all { return k } let b = self.bars.at(bar, || bar, k); if b.is_nan() { f64::INFINITY } else { bar - b } }
}
macro_rules! tuples { ($($($t:ident $i:tt)+;)+) => { $(impl<$($t: Na),+> Na for ($($t,)+) { fn na() -> Self { ($($t::na(),)+) } fn is_na(&self) -> bool { false } fn same(&self, o: &Self) -> bool { $(self.$i.same(&o.$i))&&+ } })+ } }
tuples! { A 0; A 0 B 1; A 0 B 1 C 2; A 0 B 1 C 2 D 3; A 0 B 1 C 2 D 3 E 4; A 0 B 1 C 2 D 3 E 4 F 5; A 0 B 1 C 2 D 3 E 4 F 5 G 6; A 0 B 1 C 2 D 3 E 4 F 5 G 6 H 7; A 0 B 1 C 2 D 3 E 4 F 5 G 6 H 7 I 8; A 0 B 1 C 2 D 3 E 4 F 5 G 6 H 7 I 8 J 9; A 0 B 1 C 2 D 3 E 4 F 5 G 6 H 7 I 8 J 9 K 10; A 0 B 1 C 2 D 3 E 4 F 5 G 6 H 7 I 8 J 9 K 10 L 11; }

#[derive(Clone, Debug)]
pub struct Sym { pub prefix: S, pub ticker: S, pub tz: S, pub kind: S, pub currency: S, pub base: S, pub mintick: f64, pub lot: f64, pub point: f64 }
impl Sym {
    pub fn new(id: &str, mintick: f64, lot: f64) -> Sym {
        let (p, t) = id.split_once(':').unwrap_or(("", id));
        let quote = ["USDT", "USDC", "USD", "KRW", "BTC", "EUR"].into_iter().find(|q| t.len() > q.len() && t.ends_with(q)).unwrap_or("");
        Sym { prefix: intern(p), ticker: intern(t), tz: "Etc/UTC", kind: "crypto", currency: intern(quote), base: intern(&t[..t.len() - quote.len()]), mintick, lot, point: 1.0 }
    }
    pub fn id(&self) -> S { if self.prefix.is_empty() { self.ticker } else { intern(&format!("{}:{}", self.prefix, self.ticker)) } }
}
/// Whoever gives the bars of another interval or symbol. In order of their start times, all there are. If it cannot, the reason.
pub trait Feed {
    fn bars(&self, sym: &str, tf: &str) -> Result<Vec<Bar>, String>;
    /// A chart that grows while the script is kept: the bars that start at `from` or later, as they are now. seen = the caller's note of how much it knows. None = nothing new since.
    fn later(&self, _tf: &str, _from: f64, _seen: &mut usize) -> Option<Vec<Bar>> { None }
}

/// The bars so far and the information about the chart.
pub struct Cx { pub b: Bar, pub bar_index: f64, pub tf: S, pub sym: Sym, past: Ser<Bar>, pub feed: Rc<dyn Feed>, saw: Vec<[u64; 3]> }
impl Cx {
    pub fn new(sym: Sym, tf: &str, feed: Rc<dyn Feed>) -> Cx { Cx { b: Bar::na(), bar_index: -1.0, tf: intern(&norm_tf(tf)), sym, past: Ser::default(), feed, saw: vec![] } }
    pub fn next(&mut self, b: Bar) { if self.bar_index >= 0.0 { self.past.put(self.bar_index, self.b) } self.bar_index += 1.0; self.b = b }
    /// Counts one look at condition k and gives its answer back.
    pub fn saw(&mut self, k: usize, no_value: bool, v: bool) -> bool {
        if self.saw.len() <= k { self.saw.resize(k + 1, [0; 3]) }
        let n = &mut self.saw[k];
        *n = [n[0] + 1, n[1] + u64::from(no_value), n[2] + u64::from(v)];
        v
    }
    pub fn asked(&self, k: usize) -> [u64; 3] { self.saw.get(k).copied().unwrap_or_default() }
    pub fn at(&self, k: f64) -> Bar { self.past.at(-2.0, || self.b, k) }
    pub fn end(&self) -> f64 { tf_end(self.b.t, self.tf) }
    pub fn index(&self, k: f64) -> f64 { if k.is_nan() { self.bar_index } else if k <= self.bar_index { self.bar_index - k.trunc() } else { NAN } }
}
impl Bar {
    pub fn hl2(&self) -> f64 { (self.h + self.l) / 2.0 }
    pub fn hlc3(&self) -> f64 { (self.h + self.l + self.c) / 3.0 }
    pub fn ohlc4(&self) -> f64 { (self.o + self.h + self.l + self.c) / 4.0 }
    pub fn hlcc4(&self) -> f64 { (self.h + self.l + self.c + self.c) / 4.0 }
}

/// request.security (lookahead_off): computes the bars closed by the time the chart bar closes, one after the other, and gives the last value.
pub struct Sec<U, A> { u: Option<Box<U>>, key: (S, S), bars: Vec<(Bar, f64)>, next: usize, seen: usize, last: Option<A> }
impl<U, A> Default for Sec<U, A> { fn default() -> Self { Sec { u: None, key: ("", ""), bars: vec![], next: 0, seen: 0, last: None } } }
impl<U, A: Clone> Sec<U, A> {
    pub fn eval(&mut self, cx: &Cx, sym: S, tf: S, gaps: bool, make: impl FnOnce(Cx) -> U, step: impl Fn(&mut U, Bar) -> A) -> Option<A> {
        let id = cx.sym.id();
        let sym = if sym.is_empty() || sym == cx.sym.ticker { id } else { sym };
        let tf = if tf.is_empty() { cx.tf } else { intern(&norm_tf(tf)) };
        if self.u.is_none() {
            assert!(tf_secs(tf) >= tf_secs(cx.tf), "the timeframe {tf} of request.security is shorter than the chart's ({})", cx.tf);
            let bars = cx.feed.bars(sym, tf).unwrap_or_else(|e| panic!("request.security({sym}, {tf}): {e}"));
            assert!(bars.windows(2).all(|w| w[0].t < w[1].t), "request.security({sym}, {tf}): the times run backwards");
            self.bars = bars.into_iter().map(|b| (b, tf_end(b.t, tf))).collect();
            self.key = (sym, tf);
            let s = if sym == id { cx.sym.clone() } else { Sym::new(sym, NAN, NAN) };
            self.u = Some(Box::new(make(Cx::new(s, tf, cx.feed.clone()))));
        }
        assert!(self.key == (sym, tf), "the symbol or timeframe of request.security changed on the way: {:?} → {:?}", self.key, (sym, tf));
        let now = cx.end();
        if self.bars.get(self.next).is_none_or(|b| b.1 <= now) {      // the next one may have been half a bar when it was read
            let from = if self.next == 0 { f64::NEG_INFINITY } else { self.bars[self.next - 1].1 };
            if let Some(v) = cx.feed.later(tf, from, &mut self.seen) { self.bars.truncate(self.next); self.bars.extend(v.into_iter().map(|b| (b, tf_end(b.t, tf)))) }
        }
        let (u, mut fresh) = (self.u.as_mut().expect("made above"), false);
        while self.next < self.bars.len() && self.bars[self.next].1 <= now { self.last = Some(step(u, self.bars[self.next].0)); self.next += 1; fresh = true }
        if gaps && !fresh { None } else { self.last.clone() }
    }
}

// ── Arrays, objects, maps: they share a place, not a value (Pine) ──
pub struct Arr<A>(Option<Rc<RefCell<Vec<A>>>>);
impl<A> Clone for Arr<A> { fn clone(&self) -> Self { Arr(self.0.clone()) } }
impl<A: Na> Na for Arr<A> { fn na() -> Self { Arr(None) } fn is_na(&self) -> bool { self.0.is_none() } fn same(&self, o: &Self) -> bool { matches!((&self.0, &o.0), (Some(a), Some(b)) if Rc::ptr_eq(a, b)) } }
impl<A> Default for Arr<A> { fn default() -> Self { Arr(None) } }
impl<A> Default for Obj<A> { fn default() -> Self { Obj(None) } }
impl<K, A> Default for Map<K, A> { fn default() -> Self { Map(None) } }
impl<A: Na> Arr<A> {
    pub fn from(v: Vec<A>) -> Self { Arr(Some(Rc::new(RefCell::new(v)))) }
    pub fn new(n: f64, x: A) -> Self { assert!(n >= 0.0, "size {n} of array.new"); Arr::from(vec![x; n as usize]) }
    fn r(&self) -> std::cell::Ref<'_, Vec<A>> { self.0.as_ref().expect("a na array is used").borrow() }
    fn w(&self) -> std::cell::RefMut<'_, Vec<A>> { self.0.as_ref().expect("a na array is used").borrow_mut() }
    fn ix(k: f64, n: usize, neg: bool) -> usize {
        let k = k.trunc();
        let j = if neg && k < 0.0 { k + n as f64 } else { k };
        assert!(j >= 0.0 && j < n as f64, "outside the array: [{k}] · size {n}");
        j as usize
    }
    pub fn vec(&self) -> Vec<A> { self.r().clone() }
    pub fn size(&self) -> f64 { self.r().len() as f64 }
    pub fn get(&self, k: f64, neg: bool) -> A { let v = self.r(); v[Self::ix(k, v.len(), neg)].clone() }
    pub fn set(&self, k: f64, x: A, neg: bool) { let mut v = self.w(); let j = Self::ix(k, v.len(), neg); v[j] = x }
    pub fn push(&self, x: A) { self.w().push(x) }
    pub fn unshift(&self, x: A) { self.w().insert(0, x) }
    pub fn pop(&self) -> A { self.w().pop().expect("pop on an empty array") }
    pub fn shift(&self) -> A { let mut v = self.w(); assert!(!v.is_empty(), "shift on an empty array"); v.remove(0) }
    pub fn insert(&self, k: f64, x: A, neg: bool) { let mut v = self.w(); let j = if k == v.len() as f64 { v.len() } else { Self::ix(k, v.len(), neg) }; v.insert(j, x) }
    pub fn remove(&self, k: f64, neg: bool) -> A { let mut v = self.w(); let j = Self::ix(k, v.len(), neg); v.remove(j) }
    pub fn clear(&self) { self.w().clear() }
    pub fn first(&self) -> A { self.r().first().expect("first of an empty array").clone() }
    pub fn last(&self) -> A { self.r().last().expect("last of an empty array").clone() }
    pub fn copy(&self) -> Self { Arr::from(self.vec()) }
    pub fn slice(&self, a: f64, b: f64) -> Self { let v = self.r(); assert!(a >= 0.0 && a <= b && b <= v.len() as f64, "array.slice({a}, {b}) · size {}", v.len()); Arr::from(v[a as usize..b as usize].to_vec()) }
    pub fn concat(&self, o: &Self) -> Self { let x = o.vec(); self.w().extend(x); self.clone() }
    pub fn reverse(&self) { self.w().reverse() }
    pub fn fill(&self, x: A, a: f64, b: f64) { let mut v = self.w(); let n = v.len(); let b = if b.is_nan() { n } else { (b as usize).min(n) }; for y in &mut v[(a as usize).min(b)..b] { *y = x.clone() } }
    pub fn indexof(&self, x: &A) -> f64 { self.r().iter().position(|y| y.same(x)).map_or(-1.0, |k| k as f64) }
    pub fn lastindexof(&self, x: &A) -> f64 { self.r().iter().rposition(|y| y.same(x)).map_or(-1.0, |k| k as f64) }
    pub fn includes(&self, x: &A) -> bool { self.indexof(x) >= 0.0 }
}
impl Arr<bool> {
    pub fn every(&self) -> bool { self.r().iter().all(|x| *x) }
    pub fn some(&self) -> bool { self.r().iter().any(|x| *x) }
}
impl Arr<S> { pub fn join(&self, sep: &str) -> S { intern(&self.r().join(sep)) } }
impl Arr<f64> {
    fn good(&self) -> Vec<f64> { self.r().iter().copied().filter(|x| !x.is_nan()).collect() }
    fn sorted(&self) -> Vec<f64> { let mut v = self.good(); v.sort_by(f64::total_cmp); v }
    pub fn sum(&self) -> f64 { let v = self.good(); if v.is_empty() { NAN } else { v.iter().sum() } }
    pub fn avg(&self) -> f64 { let v = self.good(); if v.is_empty() { NAN } else { v.iter().sum::<f64>() / v.len() as f64 } }
    pub fn min(&self, k: f64) -> f64 { self.sorted().get(k as usize).copied().unwrap_or(NAN) }
    pub fn max(&self, k: f64) -> f64 { let v = self.sorted(); let k = k as usize; if k < v.len() { v[v.len() - 1 - k] } else { NAN } }
    pub fn range(&self) -> f64 { self.max(0.0) - self.min(0.0) }
    pub fn median(&self) -> f64 { let v = self.sorted(); let n = v.len(); if n == 0 { NAN } else if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 } }
    pub fn variance(&self, biased: bool) -> f64 { let v = self.good(); let n = v.len() as f64; let m = v.iter().sum::<f64>() / n; v.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / if biased { n } else { n - 1.0 } }
    pub fn stdev(&self, biased: bool) -> f64 { self.variance(biased).sqrt() }
    pub fn sort(&self, desc: bool) { let mut v = self.w(); v.sort_by(|a, b| if desc { b.total_cmp(a) } else { a.total_cmp(b) }) }
    pub fn sort_indices(&self, desc: bool) -> Self { let v = self.r(); let mut i: Vec<usize> = (0..v.len()).collect(); i.sort_by(|a, b| if desc { v[*b].total_cmp(&v[*a]) } else { v[*a].total_cmp(&v[*b]) }); Arr::from(i.into_iter().map(|x| x as f64).collect()) }
    pub fn percentile_linear(&self, p: f64) -> f64 { pct_linear(&self.sorted(), p) }
    pub fn percentile_nearest(&self, p: f64) -> f64 { pct_nearest(&self.sorted(), p) }
}
/// The value at p% of the sorted values — a straight line between two of them (place = p/100 × n − 0.5).
pub fn pct_linear(v: &[f64], p: f64) -> f64 {
    if v.is_empty() { return NAN }
    let k = (p / 100.0 * v.len() as f64 - 0.5).clamp(0.0, (v.len() - 1) as f64);
    let j = k.floor() as usize;
    if j + 1 >= v.len() { v[v.len() - 1] } else { v[j] + (v[j + 1] - v[j]) * (k - j as f64) }
}
pub fn pct_nearest(v: &[f64], p: f64) -> f64 { if v.is_empty() { NAN } else { v[((p * v.len() as f64 / 100.0).ceil().max(1.0) as usize - 1).min(v.len() - 1)] } }

/// One value of a user type (shares its place).
pub struct Obj<A>(Option<Rc<RefCell<A>>>);
impl<A> Clone for Obj<A> { fn clone(&self) -> Self { Obj(self.0.clone()) } }
impl<A> Na for Obj<A> { fn na() -> Self { Obj(None) } fn is_na(&self) -> bool { self.0.is_none() } fn same(&self, o: &Self) -> bool { matches!((&self.0, &o.0), (Some(a), Some(b)) if Rc::ptr_eq(a, b)) } }
impl<A> Obj<A> {
    pub fn new(x: A) -> Self { Obj(Some(Rc::new(RefCell::new(x)))) }
    pub fn get<B>(&self, f: impl FnOnce(&A) -> B) -> B { f(&self.0.as_ref().expect("a na object is used").borrow()) }
    pub fn set(&self, f: impl FnOnce(&mut A)) { f(&mut self.0.as_ref().expect("a na object is used").borrow_mut()) }
    pub fn copy(&self) -> Self where A: Clone { Obj::new(self.get(A::clone)) }
}
/// A map — keeps the order things were put in. shortcut: looking up goes through all of them in turn (fine up to some thousand keys), add an index when larger.
pub struct Map<K, A>(Option<Rc<RefCell<Vec<(K, A)>>>>);
impl<K, A> Clone for Map<K, A> { fn clone(&self) -> Self { Map(self.0.clone()) } }
impl<K: Na, A: Na> Na for Map<K, A> { fn na() -> Self { Map(None) } fn is_na(&self) -> bool { self.0.is_none() } fn same(&self, o: &Self) -> bool { matches!((&self.0, &o.0), (Some(a), Some(b)) if Rc::ptr_eq(a, b)) } }
impl<K: Na, A: Na> Map<K, A> {
    pub fn new() -> Self { Map(Some(Rc::new(RefCell::new(vec![])))) }
    fn c(&self) -> &RefCell<Vec<(K, A)>> { self.0.as_ref().expect("a na map is used") }
    pub fn size(&self) -> f64 { self.c().borrow().len() as f64 }
    pub fn get(&self, k: K) -> A { self.c().borrow().iter().find(|e| e.0.same(&k)).map_or_else(A::na, |e| e.1.clone()) }
    pub fn contains(&self, k: K) -> bool { self.c().borrow().iter().any(|e| e.0.same(&k)) }
    pub fn put(&self, k: K, x: A) -> A { let mut v = self.c().borrow_mut(); if let Some(e) = v.iter_mut().find(|e| e.0.same(&k)) { std::mem::replace(&mut e.1, x) } else { v.push((k, x)); A::na() } }
    pub fn remove(&self, k: K) -> A { let mut v = self.c().borrow_mut(); match v.iter().position(|e| e.0.same(&k)) { Some(j) => v.remove(j).1, None => A::na() } }
    pub fn clear(&self) { self.c().borrow_mut().clear() }
    pub fn keys(&self) -> Arr<K> { Arr::from(self.c().borrow().iter().map(|e| e.0.clone()).collect()) }
    pub fn values(&self) -> Arr<A> { Arr::from(self.c().borrow().iter().map(|e| e.1.clone()).collect()) }
}

/// `for i = a to b` of v6: looks at the end value anew on every round. The direction is fixed at the beginning.
pub struct For { i: f64, step: f64, first: bool, dead: bool }
impl For {
    pub fn new(a: f64, b: f64, by: f64) -> For { let s = by.trunc().abs().max(1.0); For { i: a.trunc(), step: if a <= b { s } else { -s }, first: true, dead: a.is_nan() || b.is_nan() } }
    pub fn next(&mut self, b: f64) -> Option<f64> {
        if !self.first { self.i += self.step }
        self.first = false;
        if self.dead || b.is_nan() || if self.step > 0.0 { self.i > b.trunc() } else { self.i < b.trunc() } { None } else { Some(self.i) }
    }
}

// ── Numbers ──
/// A half goes away from 0.
pub fn round(x: f64) -> f64 { if na(x) { NAN } else { x.round() } }
pub fn round_to(x: f64, p: f64) -> f64 { if na(x) || p.is_nan() { return NAN } if p <= 0.0 { return x.round() } let (i, m) = (x.trunc(), 10f64.powf(p.min(16.0))); i + ((x - i) * m).round() / m }
pub fn to_tick(x: f64, tick: f64) -> f64 { if na(x) || !(tick > 0.0) { return NAN } (x / tick).round() * tick }
pub fn sign(x: f64) -> f64 { if x.is_nan() { NAN } else if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { 0.0 } }
pub fn avg(v: &[f64]) -> f64 { v.iter().sum::<f64>() / v.len() as f64 }
pub fn log(x: f64) -> f64 { if x > 0.0 { x.ln() } else { NAN } }
pub fn log10(x: f64) -> f64 { if x > 0.0 { x.log10() } else { NAN } }
pub fn trunc(x: f64) -> f64 { if na(x) { NAN } else { x.trunc() } }
pub fn truthy(x: f64) -> bool { !x.is_nan() && x.abs() > crate::EPS }

// ── Text ──
pub fn cat(a: S, b: S) -> S { if a == NA_S || b == NA_S { NA_S } else { intern(&format!("{a}{b}")) } }
/// str.tostring(number): up to ten decimals, without zeros at the end.
pub fn num_str(x: f64) -> S { if na(x) { return "NaN" } let s = format!("{x:.10}"); let s = s.trim_end_matches('0').trim_end_matches('.'); intern(if s == "-0" { "0" } else { s }) }
/// Shapes like "#.##" and "0.00". The converter refuses others.
pub fn num_fmt(x: f64, f: &str) -> S {
    if na(x) { return "NaN" }
    let (_, d) = f.split_once('.').unwrap_or((f, ""));
    let s = format!("{:.*}", d.len(), round_to(x, d.len() as f64));
    let zeros = d.chars().filter(|c| *c == '0').count();
    let Some((i, frac)) = s.split_once('.') else { return intern(&s) };
    let mut n = frac.len();
    while n > zeros && frac.as_bytes()[n - 1] == b'0' { n -= 1 }
    intern(&if n == 0 { i.to_string() } else { format!("{i}.{}", &frac[..n]) })
}
pub fn to_num(s: S) -> f64 { s.trim().parse().unwrap_or(NAN) }      // Pine: text that is not a number = na
pub fn substring(s: S, a: f64, b: f64) -> S { let c: Vec<char> = s.chars().collect(); let b = if b.is_nan() { c.len() } else { (b as usize).min(c.len()) }; intern(&c[(a as usize).min(b)..b].iter().collect::<String>()) }
pub fn split(s: S, d: S) -> Arr<S> { Arr::from(if d.is_empty() { s.chars().map(|c| intern(&c.to_string())).collect() } else { s.split(d).map(intern).collect() }) }

// ── Time (UTC ms) ──
/// Days since 1970-01-01 ↔ date.
pub fn days(y: i64, m: i64, d: i64) -> i64 { let (y, m) = (y + (m - 1).div_euclid(12), (m - 1).rem_euclid(12) + 1); let y = if m <= 2 { y - 1 } else { y }; let e = y.div_euclid(400); let yo = y - e * 400; let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1; e * 146_097 + yo * 365 + yo / 4 - yo / 100 + doy - 719_468 }
pub fn civil(n: i64) -> (i64, i64, i64) { let z = n + 719_468; let e = z.div_euclid(146_097); let d = z - e * 146_097; let y = (d - d / 1460 + d / 36_524 - d / 146_096) / 365; let doy = d - (365 * y + y / 4 - y / 100); let mp = (5 * doy + 2) / 153; let m = if mp < 10 { mp + 3 } else { mp - 9 }; (y + e * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1) }
const DAY: f64 = 86_400_000.0;
/// Offset of the time zone at that moment (ms). An unknown time zone stops it.
pub fn offset(tz: &str, t: f64) -> f64 {
    const H: f64 = 3_600_000.0;
    let fixed = match tz { "" | "UTC" | "GMT" | "Etc/UTC" => Some(0.0), "Asia/Seoul" | "Asia/Tokyo" => Some(9.0), "Asia/Shanghai" | "Asia/Hong_Kong" | "Asia/Singapore" => Some(8.0), "Asia/Kolkata" => Some(5.5), "Asia/Dubai" => Some(4.0), "Europe/Moscow" | "Europe/Istanbul" => Some(3.0), _ => None };
    if let Some(h) = fixed { return h * H }
    if let Some(r) = tz.strip_prefix("UTC").or_else(|| tz.strip_prefix("GMT")) {
        let (s, r) = if let Some(r) = r.strip_prefix('-') { (-1.0, r) } else { (1.0, r.strip_prefix('+').unwrap_or(r)) };
        let (h, m) = if let Some((h, m)) = r.split_once(':') { (h, m) } else if r.len() == 4 { r.split_at(2) } else { (r, "0") };
        if let (Ok(h), Ok(m)) = (h.parse::<f64>(), m.parse::<f64>()) { return s * (h + m / 60.0) * H }
    }
    // daylight saving: (normal, start in UTC, end in UTC)
    let (y, _, _) = civil((t / DAY).floor() as i64);
    let sunday = |m: i64, nth: i64| { let f = days(y, m, 1); let first = f + (3 - f).rem_euclid(7); if nth > 0 { first + 7 * (nth - 1) } else { let e = days(y, m + 1, 1) - 1; e - (e - 3).rem_euclid(7) } };      // 1970-01-01 = Thursday → Sunday = 3 (mod 7)
    let us = |std: f64| (std, sunday(3, 2) as f64 * DAY + (2.0 - std) * H, sunday(11, 1) as f64 * DAY + (1.0 - std) * H);
    let eu = |std: f64| (std, sunday(3, 0) as f64 * DAY + H, sunday(10, 0) as f64 * DAY + H);
    let (std, a, b) = match tz { "America/New_York" | "US/Eastern" | "EST5EDT" => us(-5.0), "America/Chicago" => us(-6.0), "America/Los_Angeles" => us(-8.0), "Europe/London" => eu(0.0), "Europe/Berlin" | "Europe/Paris" | "Europe/Madrid" | "Europe/Rome" | "Europe/Zurich" | "Europe/Amsterdam" => eu(1.0), _ => panic!("unknown time zone {tz}") };
    (std + if t >= a && t < b { 1.0 } else { 0.0 }) * H
}
/// (year, month, day, hour, minute, second, weekday 1 = Sunday).
pub fn parts(t: f64, tz: &str) -> [f64; 7] {
    if na(t) { return [NAN; 7] }
    let l = t + offset(tz, t);
    let n = (l / DAY).floor();
    let ((y, m, d), s) = (civil(n as i64), ((l - n * DAY) / 1000.0).floor());
    [y as f64, m as f64, d as f64, (s / 3600.0).floor(), (s % 3600.0 / 60.0).floor(), s % 60.0, (n as i64 + 4).rem_euclid(7) as f64 + 1.0]
}
pub fn timestamp(tz: &str, y: f64, mo: f64, d: f64, h: f64, mi: f64, s: f64) -> f64 {
    if [y, mo, d, h, mi, s].iter().any(|x| na(*x)) { return NAN }
    let l = days(y as i64, mo as i64, 1) as f64 * DAY + (d.trunc() - 1.0) * DAY + h.trunc() * 3.6e6 + mi.trunc() * 6e4 + s.trunc() * 1e3;
    l - offset(tz, l - offset(tz, l))
}
/// timestamp("text"): "2020-01-31", "2020-01-31T13:00:00", "31 Jan 2020 13:00 +0000", "Jan 31 2020 …".
pub fn date_text(s: &str) -> Option<f64> {
    let (mut y, mut m, mut d, mut tod, mut off, mut plain) = (None, None, None, 0.0, 0.0, vec![]);
    let t: String = s.char_indices().map(|(i, c)| if c == ',' || c == 'T' && s[..i].ends_with(|c: char| c.is_ascii_digit()) { ' ' } else { c }).collect();
    for w in t.split_whitespace() {
        let mon = w.get(..3).and_then(|p| ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|x| p.eq_ignore_ascii_case(x)));
        if let Some(k) = mon { m = Some(k as f64 + 1.0) }
        else if w.contains(':') && !w.starts_with(['+', '-']) { let v: Vec<f64> = w.trim_end_matches('Z').split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?; tod = v.iter().zip([3.6e6, 6e4, 1e3]).map(|(a, b)| a * b).sum() }
        else if w.starts_with(['+', '-']) { let v: f64 = w[1..].replace(':', "").parse().ok()?; off = ((v / 100.0).floor() * 60.0 + v % 100.0) * 6e4 * if w.starts_with('-') { -1.0 } else { 1.0 } }
        else if matches!(w, "UTC" | "GMT" | "Z") {}
        else if let Some(v) = w.strip_prefix("GMT").or(w.strip_prefix("UTC")) { let v: f64 = v.replace(':', "").parse().ok()?; let a = v.abs(); off = (if a < 100.0 { a * 60.0 } else { (a / 100.0).floor() * 60.0 + a % 100.0 }) * 6e4 * v.signum() }
        else if w.matches('-').count() == 2 { let v: Vec<f64> = w.split('-').map(|x| x.parse().ok()).collect::<Option<_>>()?; (y, m, d) = (Some(v[0]), Some(v[1]), Some(v[2])) }
        else { plain.push(w.parse::<f64>().ok()?) }
    }
    for v in plain { if v > 31.0 { y = Some(v) } else { d = Some(v) } }
    Some(timestamp("UTC", y?, m?, d.unwrap_or(1.0), 0.0, 0.0, 0.0) + tod - off)
}

/// One spelling for interval names: "240", "1D"·"D" → "1D".
pub fn norm_tf(tf: &str) -> String { if tf.len() == 1 && tf.starts_with(['D', 'W', 'M', 'S']) { format!("1{tf}") } else { tf.to_string() } }
/// (number, unit: minute m, day D, week W, month M, second S) of an interval.
pub fn tf_split(tf: &str) -> (f64, char) {
    let tf = norm_tf(tf);
    let u = tf.chars().last().filter(|c| c.is_ascii_alphabetic());
    let n = tf.trim_end_matches(|c: char| c.is_ascii_alphabetic()).parse().unwrap_or_else(|_| panic!("unknown timeframe {tf:?}"));
    match u { None => (n, 'm'), Some(c @ ('D' | 'W' | 'M' | 'S')) => (n, c), _ => panic!("unknown timeframe {tf:?}") }
}
pub fn tf_secs(tf: &str) -> f64 { let (n, u) = tf_split(tf); n * match u { 'm' => 60.0, 'D' => 86400.0, 'W' => 604_800.0, 'M' => 2_628_003.0, _ => 1.0 } }
/// Start of the bar that holds this time (UTC chart).
pub fn tf_start(t: f64, tf: &str) -> f64 {
    let (n, u) = tf_split(tf);
    match u {
        'M' => { let (y, m, _) = civil((t / DAY).floor() as i64); let k = (y * 12 + m - 1).div_euclid(n as i64) * n as i64; days(k.div_euclid(12), k.rem_euclid(12) + 1, 1) as f64 * DAY }
        'W' => { let w = 7.0 * DAY * n; ((t - 4.0 * DAY) / w).floor() * w + 4.0 * DAY }      // Monday
        'D' if n > 1.0 => { let (y, _, _) = civil((t / DAY).floor() as i64); let y0 = days(y, 1, 1) as f64 * DAY; y0 + ((t - y0) / (n * DAY)).floor() * n * DAY }      // counted from January 1 of each year
        'm' if n < 1440.0 => { let d = (t / DAY).floor() * DAY; d + ((t - d) / (n * 6e4)).floor() * n * 6e4 }
        _ => { let w = tf_secs(tf) * 1000.0; (t / w).floor() * w }
    }
}
pub fn tf_end(t: f64, tf: &str) -> f64 {
    let (n, u) = tf_split(tf);
    match u {
        'M' => { let (y, m, _) = civil((t / DAY).floor() as i64); days(y, m + n as i64, 1) as f64 * DAY }
        'D' if n > 1.0 => { let (y, _, _) = civil((t / DAY).floor() as i64); (t + n * DAY).min(days(y + 1, 1, 1) as f64 * DAY) }
        'm' if n < 1440.0 => (t + n * 6e4).min(((t / DAY).floor() + 1.0) * DAY),
        _ => t + tf_secs(tf) * 1000.0,
    }
}
/// Merges consecutive bars into a longer interval (the first bundle goes in even when not full — as TradingView does when it builds them from chart bars).
pub fn resample(b: &[Bar], tf: &str) -> Vec<Bar> {
    let mut out: Vec<Bar> = vec![];
    for x in b {
        let t = tf_start(x.t, tf);
        match out.last_mut() { Some(o) if o.t == t => { o.h = o.h.max(x.h); o.l = o.l.min(x.l); o.c = x.c; o.v += x.v } _ => out.push(Bar { t, ..*x }) }
    }
    out
}
/// True inside "0930-1600:23456". Every day when no weekdays are given. Several are separated by commas.
pub fn in_session(t: f64, s: &str, tz: &str) -> bool {
    if s.is_empty() || s == "24x7" { return true }
    let p = parts(t, tz);
    let now = p[3] * 60.0 + p[4];
    let (span, day) = s.split_once(':').unwrap_or((s, "1234567"));
    span.split(',').any(|x| {
        let (a, b) = x.trim().split_once('-').unwrap_or_else(|| panic!("unknown session {s:?}"));
        let m = |x: &str| { let v: f64 = x.trim().parse().unwrap_or_else(|_| panic!("unknown session {s:?}")); (v / 100.0).floor() * 60.0 + v % 100.0 };
        let (a, b) = (m(a), match m(b) { 0.0 => 1440.0, b => b });      // when it ends at midnight the last minute belongs to the day it began ("0000-0000:6" = Friday only)
        let on = |d: f64| day.contains(char::from(b'0' + (d as u8 - 1) % 7 + 1));
        let next = p[6] % 7.0 + 1.0;
        if a < b { now >= a && now < b && on(p[6]) } else { now >= a && on(next) || now < b && on(p[6]) }      // weekday of a session across midnight = the day it ends
    })
}
/// time(interval, session, time zone): start of the bar of that interval. na outside the session.
pub fn time_in(cx: &Cx, tf: S, sess: S, tz: S) -> f64 { let tf = if tf.is_empty() { cx.tf } else { tf }; if in_session(cx.b.t, sess, if tz.is_empty() { cx.sym.tz } else { tz }) { tf_start(cx.b.t, tf) } else { NAN } }
pub fn time_close_in(cx: &Cx, tf: S, sess: S, tz: S) -> f64 { let t = time_in(cx, tf, sess, tz); if t.is_nan() { t } else { tf_end(t, if tf.is_empty() { cx.tf } else { tf }) } }
/// timeframe.change(interval): has a new bar of that interval begun.
pub fn tf_change(cx: &Cx, tf: S) -> bool { let p = cx.at(1.0).t; !p.is_nan() && tf_start(p, tf) != tf_start(cx.b.t, tf) }

// ── Inputs ──
#[allow(non_snake_case)] pub fn parse_S(_: &str, v: &str) -> Result<S, String> { Ok(intern(v)) }
pub fn parse_f64(k: &str, v: &str) -> Result<f64, String> { v.parse::<f64>().ok().filter(|x| x.is_finite()).ok_or(format!("input {k} got {v:?}, not a number")) }
pub fn parse_bool(k: &str, v: &str) -> Result<bool, String> { match v { "true" => Ok(true), "false" => Ok(false), _ => Err(format!("input {k} is true or false: {v:?}")) } }

// ── Running ──
/// One converted script.
/// A condition of the source. n = how often it was asked, had a value missing, was true. name = what it is kept in ("" = nothing).
#[derive(Clone, Debug, PartialEq)]
pub struct Asked { pub line: u32, pub name: S, pub text: S, pub n: [u64; 3] }
pub trait Script {
    fn plots(&self) -> &'static [S];
    /// One closed bar → values in the order of plots.
    fn bar(&mut self, b: Bar, out: &mut Vec<f64>);
    fn broker(&self) -> &crate::broker::Broker;
    /// How its conditions came out on the chart's own bars (empty = it was made without counting).
    fn watched(&self) -> Vec<Asked> { vec![] }
}
impl Script for Box<dyn Script> {
    fn plots(&self) -> &'static [S] { (**self).plots() }
    fn bar(&mut self, b: Bar, out: &mut Vec<f64>) { (**self).bar(b, out) }
    fn broker(&self) -> &crate::broker::Broker { (**self).broker() }
    fn watched(&self) -> Vec<Asked> { (**self).watched() }
}
thread_local!(static WHY: Cell<Option<String>> = const { Cell::new(None) });
/// f, with a stop of the script (a panic) turned into its reason. at = bars done, for the message.
fn caught<A>(at: &Cell<usize>, f: impl FnOnce() -> Result<A, String>) -> Result<A, String> {
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| { let old = std::panic::take_hook(); std::panic::set_hook(Box::new(move |i| { if QUIET.with(Cell::get) { let m = i.payload().downcast_ref::<String>().cloned().or_else(|| i.payload().downcast_ref::<&str>().map(|s| s.to_string())); WHY.set(Some(m.unwrap_or_else(|| "stopped".into()))) } else { old(i) } })) });
    QUIET.set(true);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    QUIET.set(false);
    r.unwrap_or_else(|_| Err(format!("stopped at bar {}: {}", at.get(), WHY.take().unwrap_or_default())))
}
/// The bars a script may see: in order, every value a number.
pub fn sound(bars: &[Bar]) -> Result<(), String> {
    if bars.windows(2).any(|w| w[0].t >= w[1].t) { return Err("the bar times are not in order".into()) }
    bars.iter().find(|b| ![b.t, b.o, b.h, b.l, b.c, b.v].iter().all(|x| x.is_finite())).map_or(Ok(()), |b| Err(format!("bar {} holds a value that is not a number", b.t)))
}
pub fn start<A: Script>(make: impl FnOnce() -> Result<A, String>) -> Result<A, String> { caught(&Cell::new(0), make) }
/// More bars for a script that has seen `done` bars. After an error the script is not to be used again.
pub fn go<A: Script>(s: &mut A, done: usize, bars: &[Bar], out: &mut Vec<f64>) -> Result<(), String> {
    let at = Cell::new(done);
    out.reserve(bars.len() * s.plots().len());
    caught(&at, || { for b in bars { s.bar(*b, out); at.set(at.get() + 1) } Ok(()) })
}
/// Runs all the bars. When the script stops (outside an array and the like), the reason.
pub fn run<A: Script>(make: impl FnOnce() -> Result<A, String>, bars: &[Bar]) -> Result<(A, Vec<f64>), String> {
    sound(bars)?;
    let (mut s, mut out) = (start(make)?, vec![]);
    go(&mut s, 0, bars, &mut out)?;
    Ok((s, out))
}
thread_local!(static QUIET: Cell<bool> = const { Cell::new(false) });
