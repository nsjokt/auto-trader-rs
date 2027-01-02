// Generated — `at-pine convert dead.pine` (Pine v6). Do not edit: change the source and convert it again.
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
struct G { cx: Cx, i: Inputs, bk: Broker, dead_3: bool, far_1: bool, up_2: bool }
#[derive(Default)]
struct F1 {  }
/// big_0
impl F1 {
    fn call(&mut self, g: &mut G, mut x_4: f64) -> bool {
        let mut ret_5: bool = Na::na();
        ret_5 = gt(x_4, 100.0);
        ret_5
    }
}

#[derive(Default)]
struct M { c0: F1, s1: ta::Sma }
impl M {
    fn unit0(&mut self, g: &mut G, out: &mut [f64]) {
        g.far_1 = { let (a_, b_) = (g.cx.b.c, self.s1.f(g.cx.b.c, 50.0)); let v_ = gt(a_, b_); g.cx.saw(0, na(a_) || na(b_), v_) };
        g.up_2 = { let (a_, b_) = (g.cx.b.c, g.cx.b.o); let v_ = gt(a_, b_); g.cx.saw(1, na(a_) || na(b_), v_) };
        g.dead_3 = { let v_ = (g.up_2 && { let (a_, b_) = (g.cx.b.c, 1000.0); let v_ = gt(a_, b_); g.cx.saw(2, na(a_) || na(b_), v_) }); g.cx.saw(3, false, v_) };
        if { let v_ = (g.dead_3 && { let (a_, b_) = (g.cx.b.o, 5.0); let v_ = lt(a_, b_); g.cx.saw(4, na(a_) || na(b_), v_) }); g.cx.saw(5, false, v_) } {
            g.bk.entry("A", true, NAN, NAN, NAN, "", 0.0);
        }
        if { let v_ = (g.up_2 && g.far_1); g.cx.saw(6, false, v_) } {
            g.bk.entry("B", true, NAN, NAN, NAN, "", 0.0);
        }
        if { let v_ = { let p0_: f64 = g.cx.b.c; self.c0.call(g, p0_) }; g.cx.saw(7, false, v_) } {
            g.bk.entry("C", true, NAN, NAN, NAN, "", 0.0);
        }
        if g.up_2 {
            g.bk.entry("D", true, NAN, NAN, NAN, "", 0.0);
        }
        if { let v_ = ({ let v_ = !(g.up_2); g.cx.saw(8, false, v_) } || { let (a_, b_) = (g.cx.b.c, 0.0); let v_ = eq(a_, b_); g.cx.saw(9, na(a_) || na(b_), v_) }); g.cx.saw(10, false, v_) } {
            g.bk.close("D", NAN, NAN, false, 16);
        }
    }
}
struct W { g: G, m: M }
impl W {
    fn new(cx: Cx, i: Inputs) -> W {
        let bk = Broker::new(Conf { capital: 100000.0, size: Size::Equity, qty: 100.0, pyramid: 0.0, fee: Fee::Percent, fee_value: 0.0, slip: 0.0, on_close: false, margin: [100.0, 100.0], any: false, v6: true, tick: cx.sym.mintick, lot: cx.sym.lot, point: cx.sym.point });
        W { g: G { cx, i, bk, dead_3: Default::default(), far_1: Default::default(), up_2: Default::default() }, m: M::default() }
    }
}
pub const PLOTS: [S; 0] = [];
pub const STRATEGY: bool = true;
pub struct Pine(W);
impl Pine { pub fn new(sym: Sym, tf: &str, feed: Rc<dyn Feed>, i: Inputs) -> Pine { Pine(W::new(Cx::new(sym, tf, feed), i)) } }
impl Script for Pine {
    fn plots(&self) -> &'static [S] { &PLOTS }
    fn bar(&mut self, b: Bar, out: &mut Vec<f64>) {
        let w = &mut self.0;
        w.g.cx.next(b);
        w.g.bk.on_bar(b, w.g.cx.bar_index);
        let mut row = [NAN; 0];
        w.m.unit0(&mut w.g, &mut row);
        w.g.bk.after();
        out.extend(row);
    }
    fn broker(&self) -> &Broker { &self.0.g.bk }
    fn watched(&self) -> Vec<Asked> { let w: [(usize, u32, S, S); 11] = [(0, 3, "far", "close > ta.sma(close, 50)"), (1, 4, "up", "close > open"), (2, 6, "", "close > 1000"), (3, 6, "dead", "up and close > 1000"), (4, 7, "", "open < 5"), (5, 7, "", "dead and open < 5"), (6, 9, "", "up and far"), (7, 11, "", "big(close)"), (8, 15, "", "not up"), (9, 15, "", "close == 0"), (10, 15, "", "not up or close == 0")]; w.iter().map(|w| Asked { line: w.1, name: w.2, text: w.3, n: self.0.g.cx.asked(w.0) }).collect() }
}
