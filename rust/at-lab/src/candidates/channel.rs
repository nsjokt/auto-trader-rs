//! The sample in Rust: buys a close above the highest price of the last 20 bars, sells a close below the lowest of the last 10 — the channel rule of the textbooks, not tuned.
//! A candidate says only when. Fills, costs, spans and the verdict are at-lab's, the same for every candidate.
use super::{Candidate, Set};
use crate::data::Bars;
use crate::sim::{Signals, PLAIN};

pub static IT: Candidate = Candidate { id: "channel", what: "holds from a new 20-day high until a new 10-day low", market: "spot", signal, sets: &[
    Set { name: "base", tf: "1d", p: [20.0, 10.0, 0.0, 0.0], rules: PLAIN },
] };

/// p = [bars of the high, bars of the low]. Bar k is decided from the bars before it and its own close; at-lab fills at the next open.
fn signal(b: &Bars, p: &[f64; 4]) -> Signals {
    let (up, down) = (p[0] as usize, p[1] as usize);
    let high = |k: usize| b.h[k - up..k].iter().fold(f64::MIN, |m, x| m.max(*x));
    let low = |k: usize| b.l[k - down..k].iter().fold(f64::MAX, |m, x| m.min(*x));
    Signals {
        dir: (0..b.t.len()).map(|k| i8::from(k >= up && b.c[k] > high(k))).collect(),
        exit: (0..b.t.len()).map(|k| k >= down && b.c[k] < low(k)).collect(),
        ..Default::default()
    }
}
