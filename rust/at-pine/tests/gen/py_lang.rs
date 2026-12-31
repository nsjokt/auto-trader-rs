// Generated — `at-pine convert lang.py` (Pine v6). Do not edit: change the source and convert it again.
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
struct G { cx: Cx, i: Inputs, bk: Broker, a_27: f64, b_28: f64, down_10: f64, extra_1: f64, high__30: f64, high__66___32: f64, last_16: f64, low__29: f64, low__66___31: f64, n_33: f64, rounds_12: f64, seen_34: Arr<f64>, seen_34_on: bool, side_2: f64, size_3: f64, steps_20: f64, to_2___14: f64, to_4___18: f64, ups_23: f64, ups_23_on: bool }
#[derive(Default)]
struct F1 { total_26: f64, total_26_on: bool }
/// count_1
impl F1 {
    fn call(&mut self, g: &mut G, mut step_24: f64) -> f64 {
        let mut ret_25: f64 = Na::na();
        if !self.total_26_on { self.total_26_on = true; self.total_26 = 0.0; }
        self.total_26 = (self.total_26 + step_24);
        ret_25 = self.total_26;
        ret_25
    }
}

#[derive(Default)]
struct F2 {  }
/// grade_0
impl F2 {
    fn call(&mut self, g: &mut G, mut x_35: f64) -> f64 {
        let mut ret_36: f64 = Na::na();
        if gt(x_35, 13.0) {
            ret_36 = 3.0;
        } else {
            if gt(x_35, 10.0) {
                if gt(x_35, 100.0) {
                    ret_36 = 9.0;
                } else {
                    ret_36 = 2.0;
                }
            } else {
                ret_36 = 1.0;
            }
        }
        ret_36
    }
}

#[derive(Default)]
struct F3 {  }
/// held_2
impl F3 {
    fn call(&mut self, g: &mut G, mut x_37: f64) -> f64 {
        let mut ret_38: f64 = Na::na();
        let mut best_39: f64 = x_37;
        for k_40 in pine_range(0.0, 2.0, 1.0) {
            if eq(k_40, 1.0) {
                continue;
            }
            best_39 = max(&[best_39, (k_40 * 5.0)]);
        }
        ret_38 = best_39;
        ret_38
    }
}

#[derive(Default)]
struct M { c0: F1, c1: F1, c2: F2, c3: F3 }
impl M {
    fn unit0(&mut self, g: &mut G, out: &mut [f64]) {
        g.extra_1 = Na::na();
        g.side_2 = Na::na();
        g.size_3 = Na::na();
        if gt(g.cx.b.c, g.cx.b.o) {
            g.side_2 = 1.0;
            let t_ = (2.0, 3.0,); let mut size_38___4: f64 = t_.0; let mut extra_38___5: f64 = t_.1;
            g.size_3 = size_38___4;
            g.extra_1 = extra_38___5;
        } else {
            if gt(g.cx.b.c, 10.0) {
                g.side_2 = (-1.0);
                let t_ = (4.0, 5.0,); let mut size_41___6: f64 = t_.0; let mut extra_41___7: f64 = t_.1;
                g.size_3 = size_41___6;
                g.extra_1 = extra_41___7;
            } else {
                g.side_2 = (-2.0);
                let t_ = (6.0, 7.0,); let mut size_44___8: f64 = t_.0; let mut extra_44___9: f64 = t_.1;
                g.size_3 = size_44___8;
                g.extra_1 = extra_44___9;
            }
        }
        g.down_10 = 0.0;
        for k_11 in pine_range(5.0, 1.0, 2.0) {
            g.down_10 = ((g.down_10 * 10.0) + k_11);
        }
        g.rounds_12 = 0.0;
        g.to_2___14 = g.cx.bar_index;
        if lt(2.0, g.to_2___14) {
            let mut f_ = For::new(2.0, (g.to_2___14 - 1.0), 1.0);
            while let Some(k_15) = { let b_ = (g.to_2___14 - 1.0); f_.next(b_) } {
                g.rounds_12 = (g.rounds_12 + 1.0);
            }
        }
        g.last_16 = 7.0;
        g.to_4___18 = g.cx.bar_index;
        if lt(0.0, g.to_4___18) {
            let mut f_ = For::new(0.0, (g.to_4___18 - 1.0), 1.0);
            while let Some(last_53___19) = { let b_ = (g.to_4___18 - 1.0); f_.next(b_) } {
                g.last_16 = last_53___19;
            }
        }
        g.steps_20 = 0.0;
        for i_56___21 in pine_range(0.0, 3.0, 1.0) {
            let mut i_22: f64 = i_56___21;
            g.steps_20 = (g.steps_20 + i_22);
            i_22 = 100.0;
        }
        if !g.ups_23_on { g.ups_23_on = true; g.ups_23 = 0.0; }
        if eq(g.side_2, 1.0) {
            g.ups_23 = (g.ups_23 + 1.0);
        }
        g.a_27 = { let p0_: f64 = 1.0; self.c0.call(g, p0_) };
        g.b_28 = { let p0_: f64 = 10.0; self.c1.call(g, p0_) };
        let t_ = (1.0, g.cx.b.c,); g.low__29 = t_.0; g.high__30 = t_.1;
        let t_ = (g.high__30, g.low__29,); g.low__66___31 = t_.0; g.high__66___32 = t_.1;
        g.low__29 = g.low__66___31;
        g.high__30 = g.high__66___32;
        g.n_33 = 0.0;
        while true {
            g.n_33 = (g.n_33 + 1.0);
            if gt((g.n_33 * g.n_33), g.cx.b.c) {
                break;
            }
        }
        if !g.seen_34_on { g.seen_34_on = true; g.seen_34 = Arr::<f64>::new(0.0, Na::na()); }
        g.seen_34.push(g.cx.b.c);
        out[0] = { let p0_: f64 = g.cx.b.c; self.c2.call(g, p0_) };
        out[1] = g.side_2;
        out[2] = ((g.size_3 * 10.0) + g.extra_1);
        out[3] = g.down_10;
        out[4] = g.rounds_12;
        out[5] = g.last_16;
        out[6] = g.steps_20;
        out[7] = g.ups_23;
        out[8] = (g.b_28 - g.a_27);
        out[9] = g.cx.at(1.0).c;
        out[10] = (if !(eq(g.cx.b.c, 9.0)) { 1.0 } else { 0.0 });
        out[11] = (g.low__29 - g.high__30);
        out[12] = g.n_33;
        out[13] = g.seen_34.size();
        out[14] = { let p0_: f64 = g.cx.b.c; self.c3.call(g, p0_) };
        out[15] = ((7.0 / 2.0) + (7.0 % 4.0));
    }
}
struct W { g: G, m: M }
impl W {
    fn new(cx: Cx, i: Inputs) -> W {
        let bk = Broker::new(Conf { capital: 100000.0, size: Size::Equity, qty: 100.0, pyramid: 0.0, fee: Fee::Percent, fee_value: 0.0, slip: 0.0, on_close: false, margin: [100.0, 100.0], any: false, v6: true, tick: cx.sym.mintick, lot: cx.sym.lot, point: cx.sym.point });
        W { g: G { cx, i, bk, a_27: Na::na(), b_28: Na::na(), down_10: Na::na(), extra_1: Na::na(), high__30: Na::na(), high__66___32: Na::na(), last_16: Na::na(), low__29: Na::na(), low__66___31: Na::na(), n_33: Na::na(), rounds_12: Na::na(), seen_34: Na::na(), seen_34_on: Default::default(), side_2: Na::na(), size_3: Na::na(), steps_20: Na::na(), to_2___14: Na::na(), to_4___18: Na::na(), ups_23: Na::na(), ups_23_on: Default::default() }, m: M::default() }
    }
}
pub const PLOTS: [S; 16] = ["grade", "side", "pair", "down", "rounds", "last", "steps", "ups", "calls", "past", "not", "swap", "n", "len", "held", "div"];
pub const STRATEGY: bool = false;
pub struct Pine(W);
impl Pine { pub fn new(sym: Sym, tf: &str, feed: Rc<dyn Feed>, i: Inputs) -> Pine { Pine(W::new(Cx::new(sym, tf, feed), i)) } }
impl Script for Pine {
    fn plots(&self) -> &'static [S] { &PLOTS }
    fn bar(&mut self, b: Bar, out: &mut Vec<f64>) {
        let w = &mut self.0;
        w.g.cx.next(b);
        w.g.bk.on_bar(b, w.g.cx.bar_index);
        let mut row = [NAN; 16];
        w.m.unit0(&mut w.g, &mut row);
        w.g.bk.after();
        out.extend(row);
    }
    fn broker(&self) -> &Broker { &self.0.g.bk }
}
