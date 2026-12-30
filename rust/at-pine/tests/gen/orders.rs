// Generated — `at-pine convert orders.pine` (Pine v6). Do not edit: change the source and convert it again.
#![allow(unused, non_snake_case, non_camel_case_types, unreachable_code, while_true, clippy::all)]
use at_pine::broker::{Broker, Conf, Fee, Size};
use at_pine::{rt::*, ta};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Inputs { pub n: f64, }
impl Default for Inputs { fn default() -> Self { Inputs { n: 4.0, } } }
impl Inputs {
    pub fn set(&mut self, k: &str, v: &str) -> Result<(), String> {
        match k {
            "n" => self.n = parse_f64(k, v)?,
            _ => return Err(format!("unknown input {k}")),
        }
        Ok(())
    }
}
struct G { cx: Cx, i: Inputs, bk: Broker, n_1: f64, up_2: bool }
#[derive(Default)]
struct M {  }
impl M {
    fn unit0(&mut self, g: &mut G, out: &mut [f64]) {
        g.n_1 = g.i.n;
        g.up_2 = gt(g.cx.b.c, g.cx.at(1.0).c);
        if (eq((g.cx.bar_index % g.n_1), 0.0) && le(g.bk.size(), 0.0)) {
            g.bk.entry("L", true, NAN, NAN, NAN, "", 0.0);
        }
        if (eq((g.cx.bar_index % g.n_1), 1.0) && gt(g.bk.size(), 0.0)) {
            g.bk.exit("X", "L", NAN, NAN, [NAN, (g.bk.avg() + 5.0), NAN, (g.bk.avg() - 3.0)], [NAN, NAN, NAN]);
        }
        if eq((g.cx.bar_index % (g.n_1 * 5.0)), ((g.n_1 * 4.0) + 2.0)) {
            g.bk.close("L", NAN, NAN, false, 9);
        }
        if (eq((g.cx.bar_index % (g.n_1 * 5.0)), ((g.n_1 * 4.0) + 3.0)) && !(g.up_2)) {
            g.bk.entry("S", false, 1.0, NAN, (g.cx.b.l - 1.0), "", 0.0);
        }
        if eq((g.cx.bar_index % (g.n_1 * 5.0)), 0.0) {
            g.bk.cancel("S");
        }
        out[0] = g.bk.size();
        out[1] = (g.bk.closed.len() as f64);
        out[2] = g.bk.net;
    }
}
struct W { g: G, m: M }
impl W {
    fn new(cx: Cx, i: Inputs) -> W {
        let bk = Broker::new(Conf { capital: 10000.0, size: Size::Fixed, qty: 2.0, pyramid: 2.0, fee: Fee::Percent, fee_value: 0.1, slip: 0.0, on_close: false, margin: [100.0, 100.0], any: false, v6: true, tick: cx.sym.mintick, lot: cx.sym.lot, point: cx.sym.point });
        W { g: G { cx, i, bk, n_1: Na::na(), up_2: Default::default() }, m: M::default() }
    }
}
pub const PLOTS: [S; 3] = ["size", "closed", "net"];
pub const STRATEGY: bool = true;
pub struct Pine(W);
impl Pine { pub fn new(sym: Sym, tf: &str, feed: Rc<dyn Feed>, i: Inputs) -> Pine { Pine(W::new(Cx::new(sym, tf, feed), i)) } }
impl Script for Pine {
    fn plots(&self) -> &'static [S] { &PLOTS }
    fn bar(&mut self, b: Bar, out: &mut Vec<f64>) {
        let w = &mut self.0;
        w.g.cx.next(b);
        w.g.bk.on_bar(b, w.g.cx.bar_index);
        let mut row = [NAN; 3];
        w.m.unit0(&mut w.g, &mut row);
        w.g.bk.after();
        out.extend(row);
    }
    fn broker(&self) -> &Broker { &self.0.g.bk }
}
