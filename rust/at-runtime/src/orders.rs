//! State of an order (M93.4-A) — design docs/2026-12-23-m93-oss-order-flow-and-ui.md §4.
//!   Sent only after "sending" is in the ledger · no proof = "unknown" · unknown is settled only by asking, never by sending again · the result is saved in one transaction with wallet and position.
//! shortcut: a restart closes unfinished orders as "not_sent" — right for paper, whose wallet is saved together with the ledger; real trading (M93.4-B) has to ask the exchange for this id.
use crate::perp::{PerpError, PerpFill};
use crate::replay::{Ctx, Res};
use crate::wallet::{OrderError, SpotFill};
use std::fmt::Debug;
use std::sync::atomic::{AtomicU32, Ordering};

/// For readers (screens): want, avg_price and fee are in the quote currency of the symbol (KRW-* won, else USDT) — do not add them up across. The two orders of one transfer have the same position_id (paper_tx_…).
/// Trust an open row only while the seat of its engine (engine_leases) is alive — one that dies in the middle of a transfer leaves it at sending until the restart (the money is right).
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS orders (id TEXT PRIMARY KEY, engine TEXT NOT NULL, position_id TEXT NOT NULL, instrument_id TEXT NOT NULL, symbol TEXT NOT NULL,
  side TEXT NOT NULL, purpose TEXT NOT NULL, want REAL NOT NULL, unit TEXT NOT NULL, state TEXT NOT NULL, filled REAL, avg_price REAL, fee REAL, venue_order_id TEXT, reason TEXT,
  decided_at TEXT NOT NULL, sent_at TEXT, filled_at TEXT, saved_at TEXT);
CREATE INDEX IF NOT EXISTS orders_open ON orders (engine) WHERE state IN ('sending', 'accepted', 'partial', 'unknown');";

/// The moves allowed (now → where it can go). Ends = filled, rejected, not_sent. A late fill can still come after a cancel.
const MOVES: [(&str, &[&str]); 5] = [
    ("sending", &["accepted", "partial", "filled", "rejected", "not_sent", "unknown"]),
    ("unknown", &["accepted", "partial", "filled", "rejected", "canceled", "not_sent"]),
    ("accepted", &["partial", "filled", "canceled", "unknown"]),
    ("partial", &["partial", "filled", "canceled"]),
    ("canceled", &["partial", "filled"]),
];
pub fn may(from: &str, to: &str) -> bool { MOVES.iter().any(|(f, t)| *f == from && t.contains(&to)) }
/// The states from which `to` can be reached (an SQL IN list).
pub fn sources(to: &str) -> String { MOVES.iter().filter(|(_, t)| t.contains(&to)).map(|(f, _)| format!("'{f}'")).collect::<Vec<_>>().join(", ") }

pub const ASK_S: f64 = 5.0;            // how often to ask
pub const ASKS: u32 = 5;               // still unknown after this many questions: tell a person (and go on asking every SLOW_S)
const SLOW_S: f64 = 60.0;

/// An order to send. Unit of want = quote (amount) or base (quantity).
pub struct Order<'a> { pub engine: &'a str, pub pid: &'a str, pub inst: &'a str, pub symbol: &'a str, pub buy: bool, pub why: &'static str, pub want: f64, pub unit: &'static str }

/// What the exchange answers. On paper always Filled — tests put the others in through Ctx.venue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer { Filled, Partial, Unknown, NoSuchOrder, Refused }
pub type Venue = Box<dyn FnMut(&Order, u32) -> Answer>;      // (order, which question this is — 0 = when sending)

/// An order waiting for its result.
pub struct Wait { id: String, engine: String, pid: String, symbol: String, buy: bool, why: &'static str, state: &'static str, asks: u32, none: u32, next: f64 }

/// One fill = (average price, quantity, fee).
pub trait Filled { fn parts(&self) -> [f64; 3]; }
impl Filled for SpotFill { fn parts(&self) -> [f64; 3] { [self.avg_price, self.filled, self.fee] } }
impl Filled for PerpFill { fn parts(&self) -> [f64; 3] { [self.price, self.qty, self.fee] } }
/// The exchange refused it, or it turned out that there was no such order.
pub trait Refusal { fn refused() -> Self; }
impl Refusal for OrderError { fn refused() -> Self { OrderError::Refused } }
impl Refusal for PerpError { fn refused() -> Self { PerpError::Refused } }

/// Our order id: letters and digits, 32 at most (rule for OKX clOrdId) — time + running number of this process + hash of the engine name. The time is always the real clock (a virtual clock running the same time again would repeat ids).
fn order_id(engine: &str) -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let h = engine.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    let us = (crate::ledger::now_s() * 1e6) as i64;
    format!("at{us:x}{:04x}{h:08x}", N.fetch_add(1, Ordering::Relaxed) & 0xffff)
}

impl Ctx {
    /// Does this engine have an order whose result is unknown.
    pub fn waiting(&self, engine: &str) -> bool { self.waits.iter().any(|w| w.engine == engine) }
    /// Is an order of this position waiting for its result.
    pub fn waiting_pid(&self, pid: &str) -> bool { self.waits.iter().any(|w| w.pid == pid) }
    fn wall_us(&self) -> i64 { if self.live.as_ref().is_some_and(|l| l.quotes.is_some()) { (crate::ledger::now_s() * 1e6) as i64 } else { self.clock.us() } }

    /// The way every order goes. fill = what really fills it (changes the wallet) — called once, and only when the fill is certain.
    /// None = result unknown: the caller calls again later for the same thing (same engine, purpose, symbol and side → it asks, it does not send anew).
    pub fn send<T: Filled, E: Refusal + Debug>(&mut self, o: Order, fill: impl FnOnce(&mut Ctx) -> Res<Result<T, E>>) -> Res<Option<Result<T, E>>> {
        self.usable()?;
        let (now, sent) = (self.clock.time(), crate::replay::iso_naive(self.wall_us()));
        let at = self.waits.iter().position(|w| w.engine == o.engine && w.why == o.why && w.symbol == o.symbol && w.buy == o.buy && (o.why != "close" || w.pid == o.pid));
        let (id, was, asks, mut none) = match at {
            Some(i) => {
                let w = &mut self.waits[i];
                if now < w.next { return Ok(None) }
                w.asks += 1;
                (w.id.clone(), w.state, w.asks, w.none)
            }
            None => {
                let id = order_id(o.engine);
                let lease = self.live.as_ref().filter(|l| l.quotes.is_some()).and_then(|l| l.lease.clone());
                let r = match &self.ledger { Some((l, _)) => l.order_new(&id, &o, &crate::replay::iso_naive(self.clock.us()), &sent, lease), None => Ok(()) };
                self.written(r)?;                                    // if it could not be recorded, it is not sent
                (id, "sending", 0, 0)
            }
        };
        let answer = self.venue.as_mut().map_or(Answer::Filled, |v| v(&o, asks));
        none = if answer == Answer::NoSuchOrder && asks > 0 { none + 1 } else { 0 };
        let to = match answer {
            Answer::Filled => "filled",
            Answer::Refused if may(was, "rejected") => "rejected",
            Answer::NoSuchOrder if none >= ASKS && may(was, "not_sent") => "not_sent",      // the exchange may take it in late → believe it only after asking to the end
            Answer::Partial => "partial",
            _ if was == "sending" => "unknown",
            _ => was,
        };
        if matches!(to, "unknown" | "partial") {                     // not over until it is filled completely
            if to != was { self.order_set(&id, to, None)? }
            let next = now + if asks >= ASKS { SLOW_S } else { ASK_S };
            match at {
                Some(i) => { let w = &mut self.waits[i]; (w.state, w.next, w.none) = (to, next, none) }
                None => self.waits.push(Wait { id, engine: o.engine.into(), pid: o.pid.into(), symbol: o.symbol.into(), buy: o.buy, why: o.why, state: to, asks, none, next }),
            }
            if asks == ASKS { self.tell(format!("{} {} order: result still unknown after asking {asks} times — new entries stopped, still checking", o.symbol, if o.buy { "buy" } else { "sell" })) }
            return Ok(None);
        }
        if let Some(i) = at { self.waits.remove(i); }
        if to != "filled" { self.order_set(&id, to, Some("exchange answer".into()))?; return Ok(Some(Err(E::refused()))) }
        let r = fill(self)?;
        match &r {
            Ok(x) => { let (p, t) = (x.parts(), crate::replay::iso_naive(self.wall_us())); if let Some((l, _)) = &self.ledger { l.order_filled(&id, o.pid, p, &t) } }
            Err(e) => self.order_set(&id, "rejected", Some(format!("{e:?}")))?,
        }
        Ok(Some(r))
    }
    fn order_set(&mut self, id: &str, to: &str, reason: Option<String>) -> Res<()> {
        let r = match &self.ledger { Some((l, _)) => l.order_set(id, to, reason), None => Ok(()) };
        self.written(r)
    }
}
