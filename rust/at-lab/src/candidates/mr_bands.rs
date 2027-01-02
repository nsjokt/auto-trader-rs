//! Example: back to the middle of a band. Buys a close under the band, sells one above it, out at the middle line. Bands of Bollinger, Keltner and Donchian.
use super::kit::{ema, late, low, mean, over, ranges, running, sd, side, top};
use super::{Candidate, Set};
use crate::data::Bars;
use crate::sim::{Rules, Signals, PLAIN};

const fn set(name: &'static str, tf: &'static str, band: f64, wide: f64, short: f64) -> Set { Set { name, tf, p: [band, 20.0, wide, short], rules: Rules { stop: 0.12, ..PLAIN } } }
pub static IT: Candidate = Candidate { id: "mr_bands", what: "buys under a band and sells at its middle", market: "", signal, sets: &[
    set("1d_kelt_3.0", "1d", 1.0, 3.0, 0.0), set("1d_boll_1.5", "1d", 0.0, 1.5, 0.0), set("1d_kelt_2.5", "1d", 1.0, 2.5, 0.0), set("1d_donch", "1d", 2.0, 0.0, 0.0),
    set("2h_boll_2.0_both", "2h", 0.0, 2.0, 1.0), set("2h_kelt_2.0_both", "2h", 1.0, 2.0, 1.0), set("2h_donch_both", "2h", 2.0, 0.0, 1.0),
] };

/// p = [0 Bollinger · 1 Keltner · 2 Donchian, bars, width, 1 = shorts too].
fn signal(b: &Bars, p: &[f64; 4]) -> Signals {
    let n = p[1] as usize;
    let band = |mid: Vec<f64>, w: Vec<f64>| -> [Vec<f64>; 3] { [mid.iter().zip(&w).map(|x| x.0 - p[2] * x.1).collect(), mid.iter().zip(&w).map(|x| x.0 + p[2] * x.1).collect(), mid] };
    let [lo, hi, mid] = match p[0] as i64 {
        0 => band(running(&b.c, n), over(&b.c, n, |w| sd(w, 0))),
        1 => band(ema(&b.c, 2.0 / (p[1] + 1.0)), over(&ranges(&b.h, &b.l, &b.c), n, mean)),
        _ => { let (l, h) = (late(&over(&b.l, n, low), 1), late(&over(&b.h, n, top), 1)); let m = l.iter().zip(&h).map(|x| (x.1 + x.0) / 2.0).collect(); [l, h, m] }
    };
    let on = |k: usize| k + 1 >= n;
    let all = 0..b.t.len();
    Signals {
        dir: all.clone().map(|k| side(b.c[k] < lo[k], p[3] == 1.0 && b.c[k] > hi[k])).collect(),
        exit: all.clone().map(|k| on(k) && b.c[k] >= mid[k]).collect(), exit_short: all.map(|k| on(k) && b.c[k] <= mid[k]).collect(), ..Default::default()
    }
}
