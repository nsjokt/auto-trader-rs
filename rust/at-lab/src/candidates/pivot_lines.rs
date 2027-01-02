//! Example: lines through confirmed pivots, highs and lows of five bars on each side. trend = beyond the line through the last two highs or lows, level = beyond the last high or low itself, bounce = near the last low it buys, near the last high it sells, until a close goes beyond one of them.
//! It says which side to be on: in with every change of side, out with the next. Where it turns at one price, this closes and waits for the next change.
use super::kit::{low, top};
use super::{Candidate, Set};
use crate::data::Bars;
use crate::sim::{Signals, PLAIN};

const fn two(name: &'static str, rule: f64) -> Set { Set { name, tf: "2h", p: [5.0, rule, 0.01, 0.0], rules: PLAIN } }
pub static IT: Candidate = Candidate { id: "pivot_lines", what: "breaks of, or bounces from, lines through confirmed highs and lows", market: "", signal, sets: &[two("trend", 0.0), two("level", 1.0), two("bounce", 2.0)] };

/// p = [bars on each side of a pivot, 0 trend · 1 level · 2 bounce, how near is near].
fn signal(b: &Bars, p: &[f64; 4]) -> Signals {
    let (n, w) = (b.t.len(), p[0] as usize);
    let (mut highs, mut lows): (Vec<(usize, f64)>, Vec<(usize, f64)>) = (vec![], vec![]);
    let (mut now, mut dir, mut turn) = (0i8, vec![0i8; n], vec![false; n]);
    for k in 0..n {
        if k >= 2 * w {                                                           // a pivot is known w bars later
            let (j, r) = (k - w, k - 2 * w..=k);
            if b.h[j] == top(&b.h[r.clone()]) { highs.push((j, b.h[j])) }
            if b.l[j] == low(&b.l[r]) { lows.push((j, b.l[j])) }
        }
        let last = |l: &[(usize, f64)]| match l {
            [] => f64::NAN,
            [.., x] if p[1] > 0.0 => x.1,
            [.., a, z] => a.1 + (z.1 - a.1) / (z.0 - a.0) as f64 * (k - a.0) as f64,
            _ => f64::NAN,
        };
        let (c, up, down, was) = (b.c[k], last(&highs), last(&lows), now);
        let near = |x: f64| p[1] == 2.0 && (c / x - 1.0).abs() < p[2];
        now = if near(down) { 1 } else if near(up) { -1 } else if p[1] == 2.0 { if c > up || c < down { 0 } else { now } } else if c > up { 1 } else if c < down { -1 } else { now };
        turn[k] = now != was;
        if turn[k] { dir[k] = now }
    }
    Signals { dir, exit: turn, ..Default::default() }
}
