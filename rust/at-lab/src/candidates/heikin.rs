//! Example: a run of Heikin-Ashi bars. Three hourly ones in a row without a wick against them, in the direction of the last finished four-hour one. Out after two against it.
use super::kit::side;
use super::{Candidate, Set};
use crate::data::Bars;
use crate::sim::{Rules, Signals, PLAIN};

pub static IT: Candidate = Candidate { id: "heikin", what: "three Heikin-Ashi bars without a wick, with the four-hour one", market: "", signal, sets: &[Set { name: "1h", tf: "1h", p: [0.0; 4], rules: Rules { stop: 0.08, open_first: true, ..PLAIN } }] };

/// Open and close of the averaged bars.
fn averaged(x: &[[f64; 4]]) -> Vec<(f64, f64)> {
    let mut last: Option<(f64, f64)> = None;
    x.iter().map(|b| { let y = (last.map_or((b[0] + b[3]) / 2.0, |l| (l.0 + l.1) / 2.0), (b[0] + b[1] + b[2] + b[3]) / 4.0); last = Some(y); y }).collect()
}
fn signal(b: &Bars, _: &[f64; 4]) -> Signals {
    let n = b.t.len();
    let (mut four, mut done): (Vec<([f64; 4], f64)>, _) = (vec![], vec![0usize; n]);      // finished four-hour bars, and how many there are after each hour
    let (mut part, mut id, mut k) = ([0.0; 4], f64::NAN, 0);
    for i in 0..n {
        let g = (b.t[i] / 14400.0).floor();
        if g != id { (part, id, k) = ([b.o[i], b.h[i], b.l[i], b.c[i]], g, 0) }
        part = [part[0], part[1].max(b.h[i]), part[2].min(b.l[i]), b.c[i]];
        k += 1;
        if k == 4 { four.push((part, g)) }
        done[i] = four.len();
    }
    let wide = averaged(&four.iter().map(|x| x.0).collect::<Vec<_>>());
    let a = averaged(&(0..n).map(|i| [b.o[i], b.h[i], b.l[i], b.c[i]]).collect::<Vec<_>>());
    let near = |k: usize| 1e-12 * a[k].1.abs();
    let bull: Vec<bool> = (0..n).map(|k| a[k].1 > a[k].0 && a[k].0 - b.l[k].min(a[k].0) <= near(k)).collect();
    let bear: Vec<bool> = (0..n).map(|k| a[k].1 < a[k].0 && b.h[k].max(a[k].0) - a[k].0 <= near(k)).collect();
    let dir = (0..n).map(|k| {
        if k < 3 || done[k] == 0 { return 0 }
        let (o, c) = wide[done[k] - 1];
        let run = |x: &[bool]| x[k - 2] && x[k - 1] && x[k] && !x[k - 3];
        side(c > o && run(&bull), c < o && run(&bear))
    }).collect();
    let two = |f: fn(&(f64, f64)) -> bool| (0..n).map(|k| k > 0 && f(&a[k]) && f(&a[k - 1])).collect();
    Signals { dir, exit: two(|x| x.1 < x.0), exit_short: two(|x| x.1 > x.0), ..Default::default() }
}
