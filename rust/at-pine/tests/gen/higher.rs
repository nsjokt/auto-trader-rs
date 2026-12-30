// Generated — `at-pine convert higher.pine` (Pine v6). Do not edit: change the source and convert it again.
#![allow(unused, non_snake_case, non_camel_case_types, unreachable_code, while_true, clippy::all)]
use at_pine::broker::{Broker, Conf, Fee, Size};
use at_pine::{rt::*, ta};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Inputs { }
impl Default for Inputs { fn default() -> Self { Inputs { } } }
impl Inputs {
    pub fn set(&mut self, k: &str, v: &str) -> Result<(), String> {
        match k {
            _ => return Err(format!("unknown input {k}")),
        }
        Ok(())
    }
}
struct G { cx: Cx, i: Inputs, bk: Broker, __r_13: f64, __r_9: f64, b2_16: f64, base_15: f64, c2_1: f64, gap_6: f64, h2_4: f64, r2_5: f64, src_12: f64, src_8: f64, sum1_14: f64, sum2_10: f64 }
#[derive(Default)]
struct F1 { h_src_2: Ser<f64> }
/// rise_0
impl F1 {
    fn call(&mut self, g: &mut G, mut src_2: f64) -> f64 {
        let mut ret_3: f64 = Na::na();
        ret_3 = (if gt(src_2, self.h_src_2.at(g.cx.bar_index, || src_2, 1.0)) { 1.0 } else { 0.0 });
        self.h_src_2.put(g.cx.bar_index, src_2);
        ret_3
    }
}

#[derive(Default)]
struct M { c0: F1, s1: ta::Sum, s2: ta::Sum, sec1: Sec<W, f64>, sec2: Sec<W, (f64, f64,)>, sec3: Sec<W, f64>, sec4: Sec<W, f64>, sec5: Sec<W, f64>, sec6: Sec<W, f64> }
impl M {
    fn unit0(&mut self, g: &mut G, out: &mut [f64]) {
        g.c2_1 = { let (s_, t_, g_) = (g.cx.sym.id(), "120", false); let i_ = &g.i; self.sec1.eval(&g.cx, s_, t_, g_, |c_| W::new(c_, i_.clone()), |w_, b_| w_.unit1(b_)).unwrap_or(Na::na()) };
        let t_ = { let (s_, t_, g_) = (g.cx.sym.id(), "120", false); let i_ = &g.i; self.sec2.eval(&g.cx, s_, t_, g_, |c_| W::new(c_, i_.clone()), |w_, b_| w_.unit2(b_)).unwrap_or((Na::na(), Na::na(),)) }; g.h2_4 = t_.0; g.r2_5 = t_.1;
        g.gap_6 = { let (s_, t_, g_) = (g.cx.sym.id(), "120", true); let i_ = &g.i; self.sec3.eval(&g.cx, s_, t_, g_, |c_| W::new(c_, i_.clone()), |w_, b_| w_.unit3(b_)).unwrap_or(Na::na()) };
        g.__r_9 = Na::na();
        g.__r_9 = { let (s_, t_, g_) = (g.cx.sym.id(), "120", false); let i_ = &g.i; self.sec4.eval(&g.cx, s_, t_, g_, |c_| W::new(c_, i_.clone()), |w_, b_| w_.unit4(b_)).unwrap_or(Na::na()) };
        g.sum2_10 = g.__r_9;
        g.__r_13 = Na::na();
        g.__r_13 = { let (s_, t_, g_) = (g.cx.sym.id(), "60", false); let i_ = &g.i; self.sec5.eval(&g.cx, s_, t_, g_, |c_| W::new(c_, i_.clone()), |w_, b_| w_.unit5(b_)).unwrap_or(Na::na()) };
        g.sum1_14 = g.__r_13;
        g.b2_16 = { let (s_, t_, g_) = (g.cx.sym.id(), "120", false); let i_ = &g.i; self.sec6.eval(&g.cx, s_, t_, g_, |c_| W::new(c_, i_.clone()), |w_, b_| w_.unit6(b_)).unwrap_or(Na::na()) };
        out[0] = g.c2_1;
        out[1] = g.h2_4;
        out[2] = g.r2_5;
        out[3] = g.gap_6;
        out[4] = g.sum2_10;
        out[5] = g.sum1_14;
        out[6] = g.b2_16;
        out[7] = g.cx.b.c;
    }
    fn unit1(&mut self, g: &mut G) -> f64 {
        let mut r_ = None;
        r_ = Some(g.cx.b.c);
        r_.expect("the expression is evaluated")
    }
    fn unit2(&mut self, g: &mut G) -> (f64, f64,) {
        let mut r_ = None;
        r_ = Some((g.cx.b.h, { let p0_: f64 = g.cx.b.c; self.c0.call(g, p0_) },));
        r_.expect("the expression is evaluated")
    }
    fn unit3(&mut self, g: &mut G) -> f64 {
        let mut r_ = None;
        r_ = Some(g.cx.b.c);
        r_.expect("the expression is evaluated")
    }
    fn unit4(&mut self, g: &mut G) -> f64 {
        let mut r_ = None;
        g.src_8 = self.s1.f(g.cx.b.c, 2.0);
        r_ = Some(g.src_8);
        r_.expect("the expression is evaluated")
    }
    fn unit5(&mut self, g: &mut G) -> f64 {
        let mut r_ = None;
        g.src_12 = self.s2.f(g.cx.b.c, 2.0);
        r_ = Some(g.src_12);
        r_.expect("the expression is evaluated")
    }
    fn unit6(&mut self, g: &mut G) -> f64 {
        let mut r_ = None;
        g.base_15 = (g.cx.b.c * 2.0);
        r_ = Some(g.base_15);
        r_.expect("the expression is evaluated")
    }
}
struct W { g: G, m: M }
impl W {
    fn new(cx: Cx, i: Inputs) -> W {
        let bk = Broker::new(Conf { capital: 100000.0, size: Size::Equity, qty: 100.0, pyramid: 0.0, fee: Fee::Percent, fee_value: 0.0, slip: 0.0, on_close: false, margin: [100.0, 100.0], any: false, v6: true, tick: cx.sym.mintick, lot: cx.sym.lot, point: cx.sym.point });
        W { g: G { cx, i, bk, __r_13: Na::na(), __r_9: Na::na(), b2_16: Na::na(), base_15: Na::na(), c2_1: Na::na(), gap_6: Na::na(), h2_4: Na::na(), r2_5: Na::na(), src_12: Na::na(), src_8: Na::na(), sum1_14: Na::na(), sum2_10: Na::na() }, m: M::default() }
    }
    fn unit1(&mut self, b: Bar) -> f64 { self.g.cx.next(b); self.m.unit1(&mut self.g) }
    fn unit2(&mut self, b: Bar) -> (f64, f64,) { self.g.cx.next(b); self.m.unit2(&mut self.g) }
    fn unit3(&mut self, b: Bar) -> f64 { self.g.cx.next(b); self.m.unit3(&mut self.g) }
    fn unit4(&mut self, b: Bar) -> f64 { self.g.cx.next(b); self.m.unit4(&mut self.g) }
    fn unit5(&mut self, b: Bar) -> f64 { self.g.cx.next(b); self.m.unit5(&mut self.g) }
    fn unit6(&mut self, b: Bar) -> f64 { self.g.cx.next(b); self.m.unit6(&mut self.g) }
}
pub const PLOTS: [S; 8] = ["c2", "h2", "r2", "gap", "sum2", "sum1", "b2", "now"];
pub const STRATEGY: bool = false;
pub struct Pine(W);
impl Pine { pub fn new(sym: Sym, tf: &str, feed: Rc<dyn Feed>, i: Inputs) -> Pine { Pine(W::new(Cx::new(sym, tf, feed), i)) } }
impl Script for Pine {
    fn plots(&self) -> &'static [S] { &PLOTS }
    fn bar(&mut self, b: Bar, out: &mut Vec<f64>) {
        let w = &mut self.0;
        w.g.cx.next(b);
        w.g.bk.on_bar(b, w.g.cx.bar_index);
        let mut row = [NAN; 8];
        w.m.unit0(&mut w.g, &mut row);
        w.g.bk.after();
        out.extend(row);
    }
    fn broker(&self) -> &Broker { &self.0.g.bk }
}
