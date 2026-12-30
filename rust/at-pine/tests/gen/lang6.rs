// Generated — `at-pine convert lang6.pine` (Pine v6). Do not edit: change the source and convert it again.
// dropped or fixed: bgcolor (line 132)
// dropped or fixed: label.new (line 67, 134)
#![allow(unused, non_snake_case, non_camel_case_types, unreachable_code, while_true, clippy::all)]
use at_pine::broker::{Broker, Conf, Fee, Size};
use at_pine::{rt::*, ta};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Inputs { pub add: f64, pub word: S, }
impl Default for Inputs { fn default() -> Self { Inputs { add: 2.0, word: "on", } } }
impl Inputs {
    pub fn set(&mut self, k: &str, v: &str) -> Result<(), String> {
        match k {
            "add" => self.add = parse_f64(k, v)?,
            "word" => self.word = parse_S(k, v)?,
            _ => return Err(format!("unknown input {k}")),
        }
        Ok(())
    }
}
/// Leg
#[derive(Clone)]
struct T1 { price: f64, n: f64 }
struct G { cx: Cx, i: Inputs, bk: Broker, __s_15: f64, add_4: f64, always2_46: f64, always_12: f64, always__36: f64, arr_17: Arr<f64>, arr_17_on: bool, best_30: f64, called_41: f64, charted_42: f64, d_27: f64, down2_31: f64, gate_37: f64, h_always__36: Ser<f64>, h_kept_38: Ser<f64>, h_twice_39: Ser<f64>, inside_7: f64, jump_8: f64, kept_38: f64, kept_38_on: bool, kind_13: f64, lazy_16: bool, leg_22: Obj<T1>, leg_22_on: bool, m_29: Map<S, f64>, m_29_on: bool, n_21: f64, name_14: S, outer_40: f64, recent_33: Arr<f64>, recent_33_on: bool, s_26: f64, side_28: S, total_18: f64, twice_39: f64, up_6: bool, word_5: S }
#[derive(Default)]
struct F2 { sum_11: f64, sum_11_on: bool }
/// count_1
impl F2 {
    fn call(&mut self, g: &mut G, mut step_9: f64) -> f64 {
        let mut ret_10: f64 = Na::na();
        if !self.sum_11_on { self.sum_11_on = true; self.sum_11 = 0.0; }
        self.sum_11 = (self.sum_11 + step_9);
        ret_10 = self.sum_11;
        ret_10
    }
}

#[derive(Default)]
struct F3 {  }
/// pair_2
impl F3 {
    fn call(&mut self, g: &mut G, mut a_23: f64, mut b_24: f64) -> (f64, f64,) {
        let mut ret_25: (f64, f64,) = Na::na();
        ret_25 = ((a_23 + b_24), (a_23 - b_24),);
        ret_25
    }
}

#[derive(Default)]
struct F4 {  }
/// keep_4
impl F4 {
    fn call(&mut self, g: &mut G, mut x_34: f64) {
        g.recent_33.push(x_34);
        while gt(g.recent_33.size(), 2.0) {
            let _: f64 = g.recent_33.shift();
        }
    }
}

#[derive(Default)]
struct F5 { seen: Seen }
/// before_5
impl F5 {
    fn call(&mut self, g: &mut G) -> f64 {
        self.seen.enter(g.cx.bar_index);
        let mut ret_43: f64 = Na::na();
        ret_43 = { let k_ = self.seen.back(g.cx.bar_index, 1.0); g.h_kept_38.at(g.cx.bar_index, || g.kept_38, k_) };
        ret_43
    }
}

#[derive(Default)]
struct F6 {  }
/// bar_6
impl F6 {
    fn call(&mut self, g: &mut G) -> f64 {
        let mut ret_44: f64 = Na::na();
        ret_44 = g.cx.at(1.0).c;
        ret_44
    }
}

#[derive(Default)]
struct F7 {  }
/// flat_7
impl F7 {
    fn call(&mut self, g: &mut G) -> f64 {
        let mut ret_45: f64 = Na::na();
        ret_45 = g.h_twice_39.at(g.cx.bar_index, || g.twice_39, 1.0);
        ret_45
    }
}

#[derive(Default)]
struct F8 {  }
/// worth_0
impl F8 {
    fn call(&mut self, g: &mut G, mut this_47: Obj<T1>, mut k_48: f64) -> f64 {
        let mut ret_49: f64 = Na::na();
        ret_49 = ((this_47.get(|o_| o_.price) * this_47.get(|o_| o_.n)) * k_48);
        ret_49
    }
}

#[derive(Default)]
struct F9 { h_src_50: Ser<f64> }
/// last3_3
impl F9 {
    fn call(&mut self, g: &mut G, mut src_50: f64) -> f64 {
        let mut ret_51: f64 = Na::na();
        let mut s_52: f64 = 0.0;
        for i_53 in pine_range(0.0, 2.0, 1.0) {
            s_52 = (s_52 + nz(self.h_src_50.at(g.cx.bar_index, || src_50, i_53), 0.0));
        }
        ret_51 = s_52;
        self.h_src_50.put(g.cx.bar_index, src_50);
        ret_51
    }
}

#[derive(Default)]
struct M { c0: F2, c1: F2, c10: F5, c11: F8, c12: F9, c2: F2, c5: F3, c6: F4, c7: F5, c8: F6, c9: F7, s1: ta::Change, s2: ta::Ext, s3: Ser<f64> }
impl M {
    fn unit0(&mut self, g: &mut G, out: &mut [f64]) {
        g.add_4 = g.i.add;
        g.word_5 = g.i.word;
        g.up_6 = gt(g.cx.b.c, g.cx.b.o);
        g.inside_7 = Na::na();
        g.jump_8 = Na::na();
        if g.up_6 {
            g.inside_7 = { let p0_: f64 = 1.0; self.c0.call(g, p0_) };
            g.jump_8 = self.s1.f(g.cx.b.c, 1.0);
        }
        g.always_12 = { let p0_: f64 = 10.0; self.c1.call(g, p0_) };
        g.kind_13 = Na::na();
        if gt(g.cx.b.c, 12.0) {
            g.kind_13 = 3.0;
        } else {
            if gt(g.cx.b.c, 10.0) {
                g.kind_13 = 2.0;
            } else {
                if true {
                    g.kind_13 = 1.0;
                }
            }
        }
        g.name_14 = Na::na();
        g.__s_15 = g.kind_13;
        if eq(g.__s_15, 1.0) {
            g.name_14 = "low";
        } else {
            if eq(g.__s_15, 2.0) {
                g.name_14 = "mid";
            } else {
                if true {
                    g.name_14 = "high";
                }
            }
        }
        g.lazy_16 = (g.up_6 && eq({ let p0_: f64 = 1.0; self.c2.call(g, p0_) }, 2.0));
        if !g.arr_17_on { g.arr_17_on = true; g.arr_17 = Arr::<f64>::new(0.0, Na::na()); }
        g.arr_17.push(g.cx.b.c);
        if gt(g.arr_17.size(), 3.0) {
            g.arr_17.shift();
        }
        g.total_18 = 0.0;
        for (i_, x_20) in g.arr_17.clone().vec().into_iter().enumerate() { let i_19 = i_ as f64;
            if eq(i_19, 1.0) {
                continue;
            }
            g.total_18 = (g.total_18 + x_20);
        }
        g.n_21 = 0.0;
        while true {
            g.n_21 = (g.n_21 + 1.0);
            if gt((g.n_21 * g.n_21), g.cx.b.c) {
                break;
            }
        }
        if !g.leg_22_on { g.leg_22_on = true; g.leg_22 = Obj::new(T1 { price: 0.0, n: 1.0 }); }
        if g.up_6 {
            g.leg_22 = Obj::new(T1 { price: g.cx.b.c, n: (g.cx.bar_index + 1.0) });
        }
        { let x_ = (g.leg_22.get(|o_| o_.n) + g.add_4); g.leg_22.set(|o_| o_.n = x_) };
        let t_ = { let p0_: f64 = g.cx.b.h; let p1_: f64 = g.cx.b.l; self.c5.call(g, p0_, p1_) }; g.s_26 = t_.0; g.d_27 = t_.1;
        g.side_28 = (if g.up_6 { "Side.up" } else { "Side.down" });
        if !g.m_29_on { g.m_29_on = true; g.m_29 = Map::new(); }
        { let m_ = g.m_29.clone(); let a0_: S = g.name_14; let a1_: f64 = (nz({ let m_ = g.m_29.clone(); let a0_: S = g.name_14; m_.get(a0_) }, 0.0) + 1.0); m_.put(a0_, a1_) };
        g.best_30 = Na::na();
        if (g.side_28 == "Side.up") {
            g.best_30 = max(&[g.cx.b.o, g.cx.b.c, 11.0]);
        } else {
            g.best_30 = (-1.0);
        }
        g.down2_31 = 0.0;
        for i_32 in pine_range(6.0, 1.0, 2.0) {
            g.down2_31 = ((g.down2_31 * 10.0) + i_32);
        }
        if !g.recent_33_on { g.recent_33_on = true; g.recent_33 = Arr::<f64>::new(0.0, Na::na()); }
        if g.up_6 {
            { let p0_: f64 = g.cx.b.c; self.c6.call(g, p0_) };
        }
        g.always__36 = self.s2.f(g.cx.b.c, 2.0, 1.0, g.cx.bar_index);
        g.gate_37 = (if g.up_6 { g.h_always__36.at(g.cx.bar_index, || g.always__36, 1.0) } else { Na::na() });
        if !g.kept_38_on { g.kept_38_on = true; g.kept_38 = Na::na(); }
        g.kept_38 = g.cx.b.c;
        g.twice_39 = (g.cx.b.c * 2.0);
        g.outer_40 = Na::na();
        g.called_41 = Na::na();
        g.charted_42 = Na::na();
        if g.up_6 {
            g.called_41 = { self.c7.call(g) };
            g.charted_42 = { self.c8.call(g) };
            g.outer_40 = { self.c9.call(g) };
        }
        g.always2_46 = (if g.up_6 { { self.c10.seen.all = true; self.c10.call(g) } } else { Na::na() });
        out[0] = g.inside_7;
        out[1] = g.jump_8;
        out[2] = g.always_12;
        out[3] = g.kind_13;
        out[4] = (if (g.name_14 == "mid") { 1.0 } else { 0.0 });
        out[5] = f64::from(g.lazy_16);
        out[6] = g.total_18;
        out[7] = g.n_21;
        out[8] = { let p0_: Obj<T1> = g.leg_22.clone(); let p1_: f64 = 0.5; self.c11.call(g, p0_, p1_) };
        out[9] = (g.s_26 * g.d_27);
        out[10] = { let m_ = g.m_29.clone(); let a0_: S = "high"; m_.get(a0_) };
        out[11] = g.best_30;
        out[12] = g.down2_31;
        out[13] = { let p0_: f64 = g.cx.b.c; self.c12.call(g, p0_) };
        out[14] = { let x_ = (g.cx.b.c + g.cx.b.o); let k_ = 1.0; self.s3.step(g.cx.bar_index, x_, k_) };
        out[15] = (if (g.word_5 == "on") { (cat(g.name_14, "!").chars().count() as f64) } else { Na::na() });
        out[16] = (7.0 / 2.0);
        out[17] = g.recent_33.sum();
        out[18] = g.gate_37;
        out[19] = g.called_41;
        out[20] = g.charted_42;
        out[21] = g.always2_46;
        out[22] = g.outer_40;
        out[23] = f64::from(g.up_6);
        g.h_always__36.put(g.cx.bar_index, g.always__36);
        g.h_kept_38.put(g.cx.bar_index, g.kept_38);
        g.h_twice_39.put(g.cx.bar_index, g.twice_39);
    }
}
struct W { g: G, m: M }
impl W {
    fn new(cx: Cx, i: Inputs) -> W {
        let bk = Broker::new(Conf { capital: 100000.0, size: Size::Equity, qty: 100.0, pyramid: 0.0, fee: Fee::Percent, fee_value: 0.0, slip: 0.0, on_close: false, margin: [100.0, 100.0], any: false, v6: true, tick: cx.sym.mintick, lot: cx.sym.lot, point: cx.sym.point });
        W { g: G { cx, i, bk, __s_15: Na::na(), add_4: Na::na(), always2_46: Na::na(), always_12: Na::na(), always__36: Na::na(), arr_17: Na::na(), arr_17_on: Default::default(), best_30: Na::na(), called_41: Na::na(), charted_42: Na::na(), d_27: Na::na(), down2_31: Na::na(), gate_37: Na::na(), h_always__36: Default::default(), h_kept_38: Default::default(), h_twice_39: Default::default(), inside_7: Na::na(), jump_8: Na::na(), kept_38: Na::na(), kept_38_on: Default::default(), kind_13: Na::na(), lazy_16: Default::default(), leg_22: Na::na(), leg_22_on: Default::default(), m_29: Na::na(), m_29_on: Default::default(), n_21: Na::na(), name_14: Na::na(), outer_40: Na::na(), recent_33: Na::na(), recent_33_on: Default::default(), s_26: Na::na(), side_28: Na::na(), total_18: Na::na(), twice_39: Na::na(), up_6: Default::default(), word_5: Na::na() }, m: M::default() }
    }
}
pub const PLOTS: [S; 24] = ["inside", "jump", "always", "kind", "mid", "lazy", "total", "n", "worth", "tuple", "map", "best", "down2", "last3", "past", "len", "div", "kept", "gate", "called", "charted", "always2", "outer", "따옴표\"와 역\\슬래시"];
pub const STRATEGY: bool = false;
pub struct Pine(W);
impl Pine { pub fn new(sym: Sym, tf: &str, feed: Rc<dyn Feed>, i: Inputs) -> Pine { Pine(W::new(Cx::new(sym, tf, feed), i)) } }
impl Script for Pine {
    fn plots(&self) -> &'static [S] { &PLOTS }
    fn bar(&mut self, b: Bar, out: &mut Vec<f64>) {
        let w = &mut self.0;
        w.g.cx.next(b);
        w.g.bk.on_bar(b, w.g.cx.bar_index);
        let mut row = [NAN; 24];
        w.m.unit0(&mut w.g, &mut row);
        w.g.bk.after();
        out.extend(row);
    }
    fn broker(&self) -> &Broker { &self.0.g.bk }
}
