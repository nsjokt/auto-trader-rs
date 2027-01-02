//! Example: third new high on less volume. The close is above all closes of the last 100 (or 200) bars with less volume than the bar of the high before, for the third time in that window; then long.
use super::{Candidate, Set};
use crate::data::Bars;
use crate::sim::{Rules, Signals, PLAIN};

const RULES: Rules = Rules { hold: 31, stop: 0.05, take: 0.15, open_first: true, ..PLAIN };
pub static IT: Candidate = Candidate { id: "volume_divergence", what: "third new high on less volume than the high before", market: "", signal, sets: &[
    Set { name: "win100", tf: "1d", p: [100.0, 3.0, 0.0, 0.0], rules: RULES }, Set { name: "win200", tf: "1d", p: [200.0, 3.0, 0.0, 0.0], rules: RULES },
] };

/// p = [bars of the window, how many times].
fn signal(b: &Bars, p: &[f64; 4]) -> Signals {
    let (w, n) = (p[0] as usize, b.t.len());
    let thin: Vec<usize> = (0..n).map(|k| {
        if k < w { return 0 }
        let old = (k - w..k).fold(k - w, |m, i| if b.c[i] >= b.c[m] { i } else { m });      // of equal highs the later one
        usize::from(b.c[k] > b.c[old] && b.v[k] < b.v[old])
    }).collect();
    Signals { dir: (0..n).map(|k| i8::from(k >= w && thin[k + 1 - w..=k].iter().sum::<usize>() == p[1] as usize)).collect(), ..Default::default() }
}
