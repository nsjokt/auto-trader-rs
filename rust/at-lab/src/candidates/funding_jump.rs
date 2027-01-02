//! Example for perpetual futures: with the funding rate when it jumps. Up by half since the settlement before → long when it is positive, short when it is negative. A bar knows only what was settled before it closed.
use super::{Candidate, Set};
use crate::data::Bars;
use crate::sim::{Rules, Signals, PLAIN};

pub static IT: Candidate = Candidate { id: "funding_jump", what: "in the direction of a funding rate that jumped by half", market: "perp", signal, sets: &[
    Set { name: "base", tf: "8h", p: [0.5, 0.01, 0.0, 0.0], rules: Rules { hold: 10, stop: 0.03, take: 0.05, ..PLAIN } },
] };
/// Settlements in a year.
const YEAR: f64 = 1095.0;

/// p = [rise as a part of the rate before, which counts as at least this much a year].
fn signal(b: &Bars, p: &[f64; 4]) -> Signals {
    let dir = (0..b.t.len()).map(|k| {
        if k == 0 || b.t[k] - b.t[k - 1] != b.tf { return 0 }
        let (old, new) = (b.rate[k - 1] * YEAR, b.rate[k] * YEAR);
        if (new - old) / old.abs().max(p[1]) >= p[0] && new != 0.0 { new.signum() as i8 } else { 0 }
    }).collect();
    Signals { dir, ..Default::default() }
}
