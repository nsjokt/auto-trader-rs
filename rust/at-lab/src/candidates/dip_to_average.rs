//! Example: a dip inside a rise. Averages of 20, 60 and 120 in order for three bars, a low of the last ten within 2% of the one of 60, and the close back above the one of 10. Out at +20%, or with a close under the average of 20.
use super::kit::{low, mean, over};
use super::{Candidate, Set};
use crate::data::Bars;
use crate::sim::{Rules, Signals, PLAIN};

const OUT: Rules = Rules { stop: 0.08, open_first: true, ..PLAIN };
pub static IT: Candidate = Candidate { id: "dip_to_average", what: "buys a dip to the average of 60 inside a rise", market: "", signal, sets: &[Set { name: "fixed", tf: "1d", p: [0.0; 4], rules: Rules { take: 0.20, ..OUT } }, Set { name: "ma", tf: "1d", p: [1.0, 0.0, 0.0, 0.0], rules: OUT }] };

/// p = [1 = out with a close under the average of 20].
fn signal(b: &Bars, p: &[f64; 4]) -> Signals {
    let (n, c) = (b.t.len(), &b.c);
    let [ten, short, mid, long] = [10, 20, 60, 120].map(|w| over(c, w, mean));
    let (near, ordered) = (over(&b.l, 10, low), |k: usize| short[k] > mid[k] && mid[k] > long[k]);
    Signals {
        dir: (0..n).map(|k| i8::from(k >= 3 && (k - 2..=k).all(ordered) && near[k] <= mid[k] * 1.02 && c[k] > mid[k] && c[k] > ten[k] && c[k - 1] <= ten[k - 1])).collect(),
        exit: (0..n).map(|k| p[0] == 1.0 && c[k] < short[k]).collect(), ..Default::default()
    }
}
