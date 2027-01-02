//! Joins converted Pine scripts to the frame of candidates. Script = the generated file in this folder (written by at-lab import), candidate = the thin file in candidates/.
//! strategy() gives its own fills (at_pine::broker) as trades, indicator() the conditions on the chosen plots as signals.
//! Only at-lab's cost is taken off (the fee written in the script is used just to compute quantities). One position = one trade: what was bought or sold in parts has the return divided by its largest notional.
use crate::data::Bars;
use crate::sim::Signals;
use at_pine::broker::Broker;
use at_pine::play::{Player, Rule};
use at_pine::plugins::Pick;
use at_pine::rt::{Asked, Feed, Script, Sym};
use at_pine::Bar;
use std::rc::Rc;

pub use at_pine::play::positions;
pub mod import;
// generated modules below — at-lab import writes one line each

fn play<A: Script>(b: &Bars, make: impl FnOnce(Sym, &str, Rc<dyn Feed>) -> A) -> Result<(A, Vec<f64>), String> {
    let p = Player::new(make, &at_pine::play::tf(b.tf), if b.tick > 0.0 { b.tick } else { b.places() }, &chart(b))?;
    Ok((p.s, p.v))
}
pub(crate) fn chart(b: &Bars) -> Vec<Bar> { (0..b.t.len()).map(|i| Bar { t: b.t[i] * 1000.0, o: b.o[i], h: b.h[i], l: b.l[i], c: b.c[i], v: b.v[i] }).collect() }
/// How the conditions of a script came out over these bars.
pub fn asked<A: Script>(b: &Bars, make: impl FnOnce(Sym, &str, Rc<dyn Feed>) -> A) -> Result<Vec<Asked>, String> { Ok(play(b, make)?.0.watched()) }
/// Fills of a strategy() script → trades.
pub fn fills<A: Script>(b: &Bars, make: impl FnOnce(Sym, &str, Rc<dyn Feed>) -> A) -> Signals {
    match play(b, make) {
        Ok((s, _)) => match b.c.last() { Some(c) => Signals { fills: Some(positions(&s.broker().closed, &s.broker().open, *c)), inside: inside(b, s.broker()), ..Default::default() }, None => Signals::default() },
        Err(stop) => Signals { stop, ..Default::default() },
    }
}
/// Number of trades closed on a line inside a bar — the exit price is neither that bar's open nor its close (within the market-order slippage written in the script it counts as open or close).
fn inside(b: &Bars, k: &Broker) -> usize {
    let slip = k.c.slip * k.c.tick;
    k.closed.iter().filter(|t| [b.o[t.exit_bar as usize], b.c[t.exit_bar as usize]].iter().all(|x| { let d = (t.exit - x).abs(); d > x * 1e-9 && !(slip > 0.0 && (d - slip).abs() <= k.c.tick * 0.51) })).count()
}
/// Plot conditions of an indicator() → trades at the next open. An empty condition = that side does not exist. Closed by exit · the opposite signal (turns around on the spot) · after hold bars (0 = never).
pub fn columns<A: Script>(b: &Bars, make: impl FnOnce(Sym, &str, Rc<dyn Feed>) -> A, long: &str, short: &str, exit: &str, hold: usize) -> Signals {
    let go = || {
        let (s, v) = play(b, make)?;
        Ok(Rule::new(s.plots(), &Pick { long: long.into(), short: short.into(), exit: exit.into(), hold })?.fills(&v, s.plots().len(), &b.o))
    };
    match go() { Ok(f) => Signals { fills: Some(f), ..Default::default() }, Err(stop) => Signals { stop, ..Default::default() } }
}
