// Generated — `at-pine convert lang5.pine` (Pine v5). Do not edit: change the source and convert it again.
#![allow(unused, non_snake_case, non_camel_case_types, unreachable_code, while_true, clippy::all)]
use at_pine::broker::{Broker, Conf, Fee, Size};
use at_pine::{rt::*, ta};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Inputs { pub real: f64, }
impl Default for Inputs { fn default() -> Self { Inputs { real: 2.0, } } }
impl Inputs {
    pub fn set(&mut self, k: &str, v: &str) -> Result<(), String> {
        match k {
            "real" => self.real = parse_f64(k, v)?,
            _ => return Err(format!("unknown input {k}")),
        }
        Ok(())
    }
}
struct G { cx: Cx, i: Inputs, bk: Broker, eager_4: bool, flag_8: f64, hits_9: f64, hits_9_on: bool, odd_7: f64, real_6: f64, strategyLike_10: bool, tf_11: S, up_1: bool }
#[derive(Default)]
struct F1 { n_3: f64, n_3_on: bool }
/// count_0
impl F1 {
    fn call(&mut self, g: &mut G) -> f64 {
        let mut ret_2: f64 = Na::na();
        if !self.n_3_on { self.n_3_on = true; self.n_3 = 0.0; }
        self.n_3 = (self.n_3 + 1.0);
        ret_2 = self.n_3;
        ret_2
    }
}

#[derive(Default)]
struct M { c0: F1 }
impl M {
    fn unit0(&mut self, g: &mut G, out: &mut [f64]) {
        g.up_1 = gt(g.cx.b.c, g.cx.b.o);
        g.eager_4 = (g.up_1 & ge({ self.c0.call(g) }, 3.0));
        g.real_6 = (7.0 / g.i.real);
        g.odd_7 = (g.cx.bar_index % 2.0);
        g.flag_8 = (if truthy(g.odd_7) { 1.0 } else { 0.0 });
        if !g.hits_9_on { g.hits_9_on = true; g.hits_9 = 0.0; }
        g.hits_9 = (g.hits_9 + (if gt(g.cx.b.c, g.cx.at(1.0).c) { 1.0 } else { 0.0 }));
        g.strategyLike_10 = (eq(g.cx.bar_index, 0.0) | gt(g.cx.b.c, g.cx.at(1.0).c));
        g.tf_11 = g.cx.tf;
        out[0] = (if g.eager_4 { 1.0 } else { 0.0 });
        out[1] = f64::trunc(7.0 / 2.0);
        out[2] = g.real_6;
        out[3] = g.flag_8;
        out[4] = g.hits_9;
        out[5] = (if g.strategyLike_10 { 1.0 } else { 0.0 });
        out[6] = ((-7.0) % 3.0);
        out[7] = (if (g.tf_11 == "60") { 1.0 } else { 0.0 });
    }
}
struct W { g: G, m: M }
impl W {
    fn new(cx: Cx, i: Inputs) -> W {
        let bk = Broker::new(Conf { capital: 1000000.0, size: Size::Fixed, qty: 1.0, pyramid: 0.0, fee: Fee::Percent, fee_value: 0.0, slip: 0.0, on_close: false, margin: [0.0, 0.0], any: false, v6: false, tick: cx.sym.mintick, lot: cx.sym.lot, point: cx.sym.point });
        W { g: G { cx, i, bk, eager_4: Default::default(), flag_8: Na::na(), hits_9: Na::na(), hits_9_on: Default::default(), odd_7: Na::na(), real_6: Na::na(), strategyLike_10: Default::default(), tf_11: Na::na(), up_1: Default::default() }, m: M::default() }
    }
}
pub const PLOTS: [S; 8] = ["eager", "half", "real", "flag", "hits", "or", "mod", "tf"];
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
