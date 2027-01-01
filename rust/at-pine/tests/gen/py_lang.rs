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
struct G { cx: Cx, i: Inputs, bk: Broker, a_28: f64, at_10___47: f64, at_6___38: f64, at_8___43: f64, b_29: f64, chain_36: Arr<f64>, down_10: f64, extra_1: f64, flow_48: f64, grown_40: Arr<f64>, high__31: f64, high__66___33: f64, k_15: f64, last_17: f64, left_44: Arr<f64>, list_5___37: Arr<f64>, list_7___42: Arr<f64>, list_9___46: Arr<f64>, low__30: f64, low__66___32: f64, n_34: f64, rounds_12: f64, seen_35: Arr<f64>, seen_35_on: bool, side_2: f64, size_3: f64, steps_21: f64, ta_obv_49: f64, taken_45: f64, to_2___14: f64, to_4___19: f64, turns_41: f64, ups_24: f64, ups_24_on: bool, v_39: f64 }
#[derive(Default)]
struct F1 { total_27: f64, total_27_on: bool }
/// count_1
impl F1 {
    fn call(&mut self, g: &mut G, mut step_25: f64) -> f64 {
        let mut ret_26: f64 = Na::na();
        if !self.total_27_on { self.total_27_on = true; self.total_27 = 0.0; }
        self.total_27 = (self.total_27 + step_25);
        ret_26 = self.total_27;
        ret_26
    }
}

#[derive(Default)]
struct F2 {  }
/// grade_0
impl F2 {
    fn call(&mut self, g: &mut G, mut x_50: f64) -> f64 {
        let mut ret_51: f64 = Na::na();
        if gt(x_50, 13.0) {
            ret_51 = 3.0;
        } else {
            if gt(x_50, 10.0) {
                if gt(x_50, 100.0) {
                    ret_51 = 9.0;
                } else {
                    ret_51 = 2.0;
                }
            } else {
                ret_51 = 1.0;
            }
        }
        ret_51
    }
}

#[derive(Default)]
struct F3 {  }
/// held_2
impl F3 {
    fn call(&mut self, g: &mut G, mut x_52: f64) -> f64 {
        let mut ret_53: f64 = Na::na();
        let mut best_54: f64 = x_52;
        for k_55 in pine_range(0.0, 2.0, 1.0) {
            if eq(k_55, 1.0) {
                continue;
            }
            best_54 = max(&[best_54, (k_55 * 5.0)]);
        }
        ret_53 = best_54;
        ret_53
    }
}

#[derive(Default)]
struct M { c0: F1, c1: F1, c2: F2, c3: F3, s1: ta::Obv }
impl M {
    fn unit0(&mut self, g: &mut G, out: &mut [f64]) {
        g.ta_obv_49 = self.s1.f(&g.cx);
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
        g.k_15 = Na::na();
        if lt(2.0, g.to_2___14) {
            let mut f_ = For::new(2.0, (g.to_2___14 - 1.0), 1.0);
            while let Some(k_50___16) = { let b_ = (g.to_2___14 - 1.0); f_.next(b_) } {
                g.k_15 = k_50___16;
                g.rounds_12 = (g.rounds_12 + 1.0);
            }
        }
        g.last_17 = 7.0;
        g.to_4___19 = g.cx.bar_index;
        if lt(0.0, g.to_4___19) {
            let mut f_ = For::new(0.0, (g.to_4___19 - 1.0), 1.0);
            while let Some(last_53___20) = { let b_ = (g.to_4___19 - 1.0); f_.next(b_) } {
                g.last_17 = last_53___20;
            }
        }
        g.steps_21 = 0.0;
        for i_56___22 in pine_range(0.0, 3.0, 1.0) {
            let mut i_23: f64 = i_56___22;
            g.steps_21 = (g.steps_21 + i_23);
            i_23 = 100.0;
        }
        if !g.ups_24_on { g.ups_24_on = true; g.ups_24 = 0.0; }
        if eq(g.side_2, 1.0) {
            g.ups_24 = (g.ups_24 + 1.0);
        }
        g.a_28 = { let p0_: f64 = 1.0; self.c0.call(g, p0_) };
        g.b_29 = { let p0_: f64 = 10.0; self.c1.call(g, p0_) };
        let t_ = (1.0, g.cx.b.c,); g.low__30 = t_.0; g.high__31 = t_.1;
        let t_ = (g.high__31, g.low__30,); g.low__66___32 = t_.0; g.high__66___33 = t_.1;
        g.low__30 = g.low__66___32;
        g.high__31 = g.high__66___33;
        g.n_34 = 0.0;
        while true {
            g.n_34 = (g.n_34 + 1.0);
            if gt((g.n_34 * g.n_34), g.cx.b.c) {
                break;
            }
        }
        if !g.seen_35_on { g.seen_35_on = true; g.seen_35 = Arr::<f64>::new(0.0, Na::na()); }
        g.seen_35.push(g.cx.b.c);
        g.chain_36 = Arr::from(vec![1.0, 2.0, 3.0, 4.0]);
        g.list_5___37 = g.chain_36.clone();
        g.at_6___38 = (-1.0);
        g.v_39 = Na::na();
        while lt((g.at_6___38 + 1.0), g.list_5___37.size()) {
            g.at_6___38 = (g.at_6___38 + 1.0);
            g.k_15 = g.at_6___38;
            g.v_39 = g.list_5___37.get(g.at_6___38, true);
            if lt((g.k_15 + 1.0), g.chain_36.size()) {
                g.chain_36.set((g.k_15 + 1.0), (g.chain_36.get((g.k_15 + 1.0), true) + g.v_39), true);
            }
        }
        g.grown_40 = Arr::from(vec![1.0]);
        g.turns_41 = 0.0;
        g.list_7___42 = g.grown_40.clone();
        g.at_8___43 = (-1.0);
        while lt((g.at_8___43 + 1.0), g.list_7___42.size()) {
            g.at_8___43 = (g.at_8___43 + 1.0);
            g.v_39 = g.list_7___42.get(g.at_8___43, true);
            g.turns_41 = (g.turns_41 + 1.0);
            if eq(g.turns_41, 2.0) {
                continue;
            }
            if lt(g.grown_40.size(), 6.0) {
                g.grown_40.push(9.0);
            }
        }
        g.left_44 = Arr::from(vec![1.0, 2.0, 3.0, 4.0]);
        g.taken_45 = 0.0;
        g.list_9___46 = g.left_44.clone();
        g.at_10___47 = (-1.0);
        while lt((g.at_10___47 + 1.0), g.list_9___46.size()) {
            g.at_10___47 = (g.at_10___47 + 1.0);
            g.v_39 = g.list_9___46.get(g.at_10___47, true);
            g.taken_45 = (g.taken_45 + g.v_39);
            g.left_44.remove(0.0, true);
        }
        g.flow_48 = 0.0;
        if gt(g.cx.b.c, g.cx.b.o) {
            g.flow_48 = g.ta_obv_49;
        }
        out[0] = { let p0_: f64 = g.cx.b.c; self.c2.call(g, p0_) };
        out[1] = g.side_2;
        out[2] = ((g.size_3 * 10.0) + g.extra_1);
        out[3] = g.down_10;
        out[4] = g.rounds_12;
        out[5] = g.last_17;
        out[6] = g.steps_21;
        out[7] = g.ups_24;
        out[8] = (g.b_29 - g.a_28);
        out[9] = g.cx.at(1.0).c;
        out[10] = (if !(eq(g.cx.b.c, 9.0)) { 1.0 } else { 0.0 });
        out[11] = (g.low__30 - g.high__31);
        out[12] = g.n_34;
        out[13] = g.seen_35.size();
        out[14] = { let p0_: f64 = g.cx.b.c; self.c3.call(g, p0_) };
        out[15] = ((7.0 / 2.0) + (7.0 % 4.0));
        out[16] = g.chain_36.get(3.0, true);
        out[17] = g.turns_41;
        out[18] = g.taken_45;
        out[19] = g.flow_48;
    }
}
struct W { g: G, m: M }
impl W {
    fn new(cx: Cx, i: Inputs) -> W {
        let bk = Broker::new(Conf { capital: 100000.0, size: Size::Equity, qty: 100.0, pyramid: 0.0, fee: Fee::Percent, fee_value: 0.0, slip: 0.0, on_close: false, margin: [100.0, 100.0], any: false, v6: true, tick: cx.sym.mintick, lot: cx.sym.lot, point: cx.sym.point });
        W { g: G { cx, i, bk, a_28: Na::na(), at_10___47: Na::na(), at_6___38: Na::na(), at_8___43: Na::na(), b_29: Na::na(), chain_36: Na::na(), down_10: Na::na(), extra_1: Na::na(), flow_48: Na::na(), grown_40: Na::na(), high__31: Na::na(), high__66___33: Na::na(), k_15: Na::na(), last_17: Na::na(), left_44: Na::na(), list_5___37: Na::na(), list_7___42: Na::na(), list_9___46: Na::na(), low__30: Na::na(), low__66___32: Na::na(), n_34: Na::na(), rounds_12: Na::na(), seen_35: Na::na(), seen_35_on: Default::default(), side_2: Na::na(), size_3: Na::na(), steps_21: Na::na(), ta_obv_49: Na::na(), taken_45: Na::na(), to_2___14: Na::na(), to_4___19: Na::na(), turns_41: Na::na(), ups_24: Na::na(), ups_24_on: Default::default(), v_39: Na::na() }, m: M::default() }
    }
}
pub const PLOTS: [S; 20] = ["grade", "side", "pair", "down", "rounds", "last", "steps", "ups", "calls", "past", "not", "swap", "n", "len", "held", "div", "chain", "turns", "taken", "flow"];
pub const STRATEGY: bool = false;
pub struct Pine(W);
impl Pine { pub fn new(sym: Sym, tf: &str, feed: Rc<dyn Feed>, i: Inputs) -> Pine { Pine(W::new(Cx::new(sym, tf, feed), i)) } }
impl Script for Pine {
    fn plots(&self) -> &'static [S] { &PLOTS }
    fn bar(&mut self, b: Bar, out: &mut Vec<f64>) {
        let w = &mut self.0;
        w.g.cx.next(b);
        w.g.bk.on_bar(b, w.g.cx.bar_index);
        let mut row = [NAN; 20];
        w.m.unit0(&mut w.g, &mut row);
        w.g.bk.after();
        out.extend(row);
    }
    fn broker(&self) -> &Broker { &self.0.g.bk }
}
