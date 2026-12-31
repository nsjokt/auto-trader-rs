//! A converted script run over one coin's bars: its trades (at-lab) and the position it wants next (the paper engine, at-engines/plugin.rs) — one implementation for both (M107.4b).
//! strategy() trades by its own orders (broker.rs), indicator() by the plot conditions of its header. All bars from the first one, always.
use crate::broker::{At, Broker, Trade};
use crate::plugins::{test, Pick, Test};
use crate::rt::{go, resample, sound, start, Feed, Script, Sym, S};
use crate::Bar;
use std::cell::RefCell;
use std::rc::Rc;

/// (symbol, chart interval, bars of other intervals) → the script, ready to be run over bars.
pub type Make = fn(Sym, &str, Rc<dyn Feed>) -> Box<dyn Script>;

/// One trade, written as the place of the signal bar and a price. No exit = still held. It does not overlap the trade before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill { pub side: i8, pub entry: (usize, f64), pub exit: Option<(usize, f64)> }
impl Fill {
    /// This trade as seen up to bar k only. While it is open the entry price is not shown (buying more changes the average).
    pub fn upto(self, k: usize) -> Option<Fill> {
        let exit = self.exit.filter(|x| x.0 <= k);
        (self.entry.0 <= k).then(|| Fill { exit, entry: (self.entry.0, if exit.is_some() { self.entry.1 } else { 0.0 }), ..self })
    }
}

/// Only the bars of this symbol. Longer intervals are made by merging, and asking for another symbol stops it.
struct Own { id: String, chart: RefCell<Vec<Bar>> }
impl Feed for Own {
    fn bars(&self, sym: &str, tf: &str) -> Result<Vec<Bar>, String> {
        if sym != self.id { return Err(format!("asks for another symbol ({sym}) — a candidate test gives the bars of one symbol only")) }
        Ok(resample(&self.chart.borrow(), tf))
    }
    fn later(&self, tf: &str, from: f64, seen: &mut usize) -> Option<Vec<Bar>> {
        let c = self.chart.borrow();
        if std::mem::replace(seen, c.len()) == c.len() { return None }
        Some(resample(&c[c.partition_point(|b| b.t < from)..], tf))
    }
}
/// The chart interval in Pine's words, from the length of a bar (seconds).
pub fn tf(secs: f64) -> String { if secs >= 86400.0 { format!("{}D", secs / 86400.0) } else { format!("{}", secs / 60.0) } }
/// The longest number of decimals in the prices of all bars (up to the eighth — beyond that it is floating-point dust). shortcut: not the real tick of the exchange, carry the tick in the data before measuring a script that sets stops in ticks.
pub fn places<'a>(v: impl Iterator<Item = &'a f64>) -> f64 {
    let n = v.map(|x| format!("{x:.8}").trim_end_matches('0').split_once('.').map_or(0, |p| p.1.len())).max().unwrap_or(2);
    10f64.powi(-(n as i32))
}

/// A script kept between bars. v = the plots of every bar so far.
pub struct Player<A> { own: Rc<Own>, pub s: A, pub v: Vec<f64> }
impl<A: Script> Player<A> {
    /// Made with these bars and run over them.
    pub fn new(make: impl FnOnce(Sym, &str, Rc<dyn Feed>) -> A, tf: &str, tick: f64, bars: &[Bar]) -> Result<Self, String> {
        sound(bars)?;
        let own = Rc::new(Own { id: "LAB:COIN".into(), chart: RefCell::new(bars.to_vec()) });
        let mut p = Player { s: start(|| Ok(make(Sym::new(&own.id, tick, 1e-8), tf, own.clone())))?, own, v: vec![] };
        go(&mut p.s, 0, bars, &mut p.v)?;
        Ok(p)
    }
    /// The bars after the ones it has seen. After an error (the script stopped) it is not to be used again.
    pub fn feed(&mut self, bars: &[Bar]) -> Result<(), String> {
        sound(bars)?;
        let done = self.own.chart.borrow().len();
        if self.own.chart.borrow().last().zip(bars.first()).is_some_and(|(a, b)| a.t >= b.t) { return Err("the bar times are not in order".into()) }
        self.own.chart.borrow_mut().extend_from_slice(bars);
        go(&mut self.s, done, bars, &mut self.v)
    }
}

/// Bundles a position from 0 to 0 (or until it reverses) into one trade. last = the last close (values what is open).
pub fn positions(closed: &[Trade], open: &[Trade], last: f64) -> Vec<Fill> {
    // (entry bar, exit bar, side, quantity, entry price, exit price, position number)
    let mut lots: Vec<(usize, Option<usize>, f64, f64, f64, f64, u64)> = closed.iter().map(|t| (t.entry_bar as usize, Some(t.exit_bar as usize), t.dir, t.qty, t.entry, t.exit, t.pos)).chain(open.iter().map(|t| (t.entry_bar as usize, None, t.dir, t.qty, t.entry, last, t.pos))).collect();
    lots.sort_by_key(|l| (l.6, l.0, l.1.unwrap_or(usize::MAX)));
    let mut out = vec![];
    for g in lots.chunk_by(|a, b| a.6 == b.6) {
        let (side, end) = (g[0].2, g.iter().map(|l| l.1).collect::<Option<Vec<_>>>().and_then(|v| v.into_iter().max()));
        let (qty, paid) = g.iter().fold((0.0, 0.0), |a, l| (a.0 + l.3, a.1 + l.3 * l.4));
        // the largest notional: at every bar with an entry, what was held then
        let most = g.iter().map(|l| g.iter().filter(|m| m.0 <= l.0 && m.1.is_none_or(|e| e >= l.0)).map(|m| m.3 * m.4).sum::<f64>()).fold(0.0, f64::max);
        let won: f64 = g.iter().map(|l| side * l.3 * (l.5 - l.4)).sum();
        let (one, avg) = (g.len() == 1, paid / qty);
        let r = side * won / most;
        out.push(Fill { side: side as i8, entry: (g[0].0, if one { g[0].4 } else if end.is_some() { avg } else { last / (1.0 + r) }), exit: end.map(|e| (e, if one { g[0].5 } else { avg * (1.0 + r) })) });
    }
    out
}

/// One plot condition of a header; empty text = never.
struct Cond(Option<Test>);
impl Cond {
    fn new(names: &[&str], s: &str) -> Result<Cond, String> { if s.is_empty() { Ok(Cond(None)) } else { test(names, s).map(|t| Cond(Some(t))) } }
    fn on(&self, r: &[f64]) -> bool {
        match &self.0 { None => false, Some((a, None)) => r[*a].is_finite() && r[*a] != 0.0, Some((a, Some((more, x)))) => { let y = match x { Ok(k) => r[*k], Err(x) => *x }; if *more { r[*a] > y } else { r[*a] < y } } }
    }
}
/// The three conditions of an indicator() and its longest holding (bars, 0 = none).
pub struct Rule { long: Cond, short: Cond, exit: Cond, hold: usize }
impl Rule {
    pub fn new(names: &[&str], p: &Pick) -> Result<Rule, String> { Ok(Rule { long: Cond::new(names, &p.long)?, short: Cond::new(names, &p.short)?, exit: Cond::new(names, &p.exit)?, hold: p.hold }) }
    /// The open of bar k, after the plots of bar k−1: (is the holding closed, the side to open). Closed by = exit · the opposite signal (reverses on the spot) · hold bars.
    fn turn(&self, row: &[f64], held: Option<(i8, usize)>, k: usize) -> (bool, i8) {
        let (x, want) = (self.exit.on(row), self.long.on(row) as i8 - self.short.on(row) as i8);
        let out = held.is_some_and(|(side, since)| x || want == -side || (self.hold > 0 && k - since >= self.hold));
        (out, if want != 0 && !x && (held.is_none() || out) { want } else { 0 })
    }
    /// Plot conditions of an indicator() → trades at the next open. v = the plots of every bar.
    pub fn fills(&self, v: &[f64], width: usize, open: &[f64]) -> Vec<Fill> {
        let mut out: Vec<Fill> = vec![];
        for (k, row) in v.chunks(width).enumerate().take(open.len().saturating_sub(1)).map(|(i, r)| (i + 1, r)) {
            let (close, side) = self.turn(row, out.last().filter(|f| f.exit.is_none()).map(|f| (f.side, f.entry.0)), k);
            if let Some(f) = out.last_mut().filter(|_| close) { f.exit = Some((k, open[k])) }
            if side != 0 { out.push(Fill { side, entry: (k, open[k]), exit: None }) }
        }
        out
    }
}

/// What to hold after the next open. side 0 = nothing. opened = the script opens this holding at that very open; limit·stop = prices that close all of it (NaN = none).
#[derive(Clone, Copy, Debug)]
pub struct Want { pub side: i8, pub opened: bool, pub limit: f64, pub stop: f64 }
/// One holding by bars: from the open of `from` until the open of bar `to`, or until somewhere inside it (inside). None = still held.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span { pub side: i8, pub from: usize, pub to: Option<usize>, pub inside: bool }

/// The paper engine's view of a script: give it every bar so far, ask what to hold.
pub struct Seat { make: Make, tf: String, pick: Option<Pick>, bars: Vec<Bar>, tick: f64, p: Option<(Player<Box<dyn Script>>, Option<Rule>)>, spans: Vec<Span> }
impl Seat {
    /// pick = the header's conditions of an indicator(), None = strategy().
    pub fn new(make: Make, secs: f64, pick: Option<Pick>) -> Seat { Seat { make, tf: tf(secs), pick, bars: vec![], tick: f64::INFINITY, p: None, spans: vec![] } }
    /// All bars from the store's first one to the one that just closed. When the earlier ones are what it saw before, only the new ones are run.
    pub fn see(&mut self, bars: &[Bar]) -> Result<(), String> {
        let n = self.bars.len();
        let mut kept = self.p.is_some() && bars.len() >= n && bars[..n] == self.bars[..];
        if kept && bars.len() == n { return Ok(()) }
        let tick = places(bars[if kept { n } else { 0 }..].iter().flat_map(|b| [&b.o, &b.h, &b.l, &b.c]));
        kept &= tick >= self.tick;
        if !kept { (self.p, self.tick) = (None, tick); self.spans.clear(); self.bars.clear() }
        let r = self.run(&bars[self.bars.len()..]);
        if r.is_err() { self.p = None }      // a stopped script starts over from the first bar
        r
    }
    fn run(&mut self, new: &[Bar]) -> Result<(), String> {
        if let Some((p, _)) = &mut self.p { p.feed(new)? } else {
            let p = Player::new(self.make, &self.tf, self.tick, new)?;
            let rule = self.pick.as_ref().map(|k| Rule::new(p.s.plots(), k)).transpose()?;
            self.p = Some((p, rule));
        }
        let (p, rule) = self.p.as_ref().ok_or("no script")?;
        let Some(rule) = rule else { self.bars.extend_from_slice(new); return Ok(()) };
        let w = p.s.plots().len();
        for b in new {
            self.bars.push(*b);
            let k = self.bars.len() - 1;
            if k > 0 { turn(rule, &p.v[(k - 1) * w..k * w], &mut self.spans, k); }
        }
        Ok(())
    }
    /// What it holds after the next open, if that open is p. Err = the script did or asks for something the paper engine cannot do.
    pub fn want(&self, p: f64) -> Result<Want, String> {
        let (n, none) = (self.bars.len(), Want { side: 0, opened: false, limit: f64::NAN, stop: f64::NAN });
        let Some((pl, rule)) = self.p.as_ref().filter(|_| n > 0) else { return Ok(none) };
        if !(p > 0.0 && p.is_finite()) { return Err(format!("odd value for the next open: {p}")) }
        if let Some(rule) = rule {
            let (w, mut s) = (pl.s.plots().len(), self.spans.clone());
            turn(rule, &pl.v[(n - 1) * w..], &mut s, n);
            return Ok(s.last().filter(|x| x.to.is_none()).map_or(none, |x| Want { side: x.side, opened: x.from == n, ..none }))
        }
        let b = pl.s.broker().next_open(p);
        fit(&b)?;
        let Some(t) = b.open.first() else { return Ok(none) };
        let (limit, stop) = b.guard_lines().map_err(|e| format!("a script the paper engine cannot do: {e}"))?;
        Ok(Want { side: t.dir as i8, opened: from(t) == n, limit, stop })
    }
    /// Err = something the script did on these bars that the paper engine cannot do.
    pub fn fit(&self) -> Result<(), String> { self.p.as_ref().map_or(Ok(()), |p| fit(p.0.s.broker())) }
    /// The script's own holdings over the bars seen. A holding closed and opened again on the same side at the same open is one.
    pub fn spans(&self) -> Vec<Span> {
        let mut l = self.spans.clone();
        if let (Some((p, None)), true) = (&self.p, l.is_empty()) {
            let b = p.s.broker();
            l = b.closed.iter().map(|t| Span { side: t.dir as i8, from: from(t), to: Some(t.exit_bar as usize + usize::from(t.exit_at == At::Close)), inside: t.exit_at == At::Line }).chain(b.open.iter().map(|t| Span { side: t.dir as i8, from: from(t), to: None, inside: false })).collect();
        }
        let mut out: Vec<Span> = vec![];
        for s in l {
            match out.last_mut() { Some(o) if o.to == Some(s.from) && o.side == s.side && !o.inside => (o.to, o.inside) = (s.to, s.inside), _ => out.push(s) }
        }
        out.retain(|s| s.from < self.bars.len() && (s.to != Some(s.from) || s.inside));
        for s in &mut out { if s.to.is_some_and(|t| t >= self.bars.len()) { s.to = None } }
        out
    }
    pub fn plots(&self) -> &'static [S] { self.p.as_ref().map_or(&[], |p| p.0.s.plots()) }
}
fn fit(b: &Broker) -> Result<(), String> {
    if b.odd.is_empty() { Ok(()) } else { Err(format!("a script the paper engine cannot do: {}", b.odd.iter().map(|o| format!("bar {}: {}", o.1 + 1.0, o.0)).collect::<Vec<_>>().join(" · "))) }
}
fn from(t: &Trade) -> usize { t.entry_bar as usize + usize::from(t.entry_at == At::Close) }
fn turn(rule: &Rule, row: &[f64], l: &mut Vec<Span>, k: usize) {
    let (close, side) = rule.turn(row, l.last().filter(|s| s.to.is_none()).map(|s| (s.side, s.from)), k);
    if close { if let Some(s) = l.last_mut() { s.to = Some(k) } }
    if side != 0 { l.push(Span { side, from: k, to: None, inside: false }) }
}
