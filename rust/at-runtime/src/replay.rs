//! Replay driver — same order as the Python backtest/replay/driver.ReplayDriver.run (bar-close events, layer of the 1-minute watch).
//! Engines plug in through the trait Engine. There is no decision on ticks: a fixed_tick engine with the 1-minute watch (minute_guard) had its tick decisions off in Python too
//! (guard_external). So events = times of bar closes only, and right before each bar close and at the end the 1-minute bars finished since then are looked at in time order
//! (Python looked at a few on every event of the path, but exits go by the end of the minute, so the result is the same — proved by the trade goldens).
use crate::clock::{bar_index, SimClock};
use crate::data::Minutes;
use crate::market::{synthetic_book, HistMarket};
use crate::ledger::Ledger;
use crate::limits::Limits;
use crate::perp::PerpWallet;
use crate::quotes::Quotes;
use crate::risk::{Decision, RestoredOpen, Risk};
use crate::store::{Bar, BarStore};
use crate::wallet::SpotWallet;
use at_core::fill::Level;
use at_core::guard::{evaluate_minute, Bar as GBar, Pos, Reason};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub type Res<T> = Result<T, String>;

/// Asked this long after the last settlement = the funding data has ended (settlements are at most 8 hours apart).
const FUNDING_GAP_MS: i64 = 9 * 3_600_000;

/// What the engines run in (replay = virtual clock, past prices, paper wallets).
pub struct Ctx {
    pub clock: SimClock,
    pub market: HistMarket,
    pub stores: HashMap<(String, String), BarStore>,   // (instrument id, bar interval)
    pub minutes: HashMap<String, Minutes>,             // symbol → 1-minute bars
    pub wallet: SpotWallet,
    pub perps: HashMap<String, (PerpWallet, String)>,  // engine → (futures wallet, paper_state key). Engines in here do not use the spot wallet
    pub risk: Risk,
    pub half_spread: f64,
    pub depth_usd: f64,
    pub trades: Vec<Value>,                            // trade rows of the ledger (columns of the trades table)
    pub ledger: Option<(Ledger, String)>,              // (ledger, paper_state key of this engine's wallet). None = memory only (goldens)
    pub live: Option<Live>,                            // only when running all the time (live.rs)
    pub funding: HashMap<String, Vec<(i64, f64)>>,     // symbol → past funding (replay only, live = the market data service)
    pub funding_gaps: std::cell::RefCell<std::collections::BTreeMap<String, (i64, i64)>>,      // replay: "exchange:symbol" → (end of the funding data, latest time asked beyond it) in ms. Funding beyond it counts as 0, so the caller decides whether to stop
    pub broken: Option<String>,                        // a fill could not be put in the ledger → the loop ends and starts again
    pub minute_files: HashMap<String, Vec<PathBuf>>,   // symbol → files of 1-minute bars (the replay reads them only while the symbol is held — several GB with dozens of symbols)
    pub spots: HashMap<String, (SpotWallet, String)>,  // engine → (spot wallet, wallet slot) — when one replay has several spot engines · the Binance spot of an engine holding several wallets
    pub krws: HashMap<String, (SpotWallet, String)>,   // engine → (KRW spot wallet, wallet slot) — a two-market engine's Upbit side
    pub also: HashMap<String, String>,                 // engine → name of the adjustment rows counted in its book (rebalancing)
    pub fx: Option<FxTable>,                           // past exchange rate (replay only, live = the market data service)
    pub notes: Vec<(f64, String)>,                     // what a person should know (time, text), the last 10 — goes out in the status file, the desk sends it on (desk/tell.rs)
    pub waits: Vec<crate::orders::Wait>,               // orders whose result is unknown (orders.rs)
    pub unsold: Vec<String>,                           // closes that were tried and did not work (position ids) — live tries again on the next tick and tells it when that lasts (live.rs)
    pub venue: Option<crate::orders::Venue>,           // answers of an exchange put in by tests. None = always filled at once (paper)
    pub why: std::cell::RefCell<Vec<Value>>,           // values the engine compared in this decision (saw) — go out in the status file for the screens, not used for deciding
    pub entry_block: Option<String>,                   // if set, no new entries (stop switch, error)
    pub arrived: Option<Vec<String>>,                  // judging the same close again because these bars ("id interval") came after the deadline (user, 12-28: a strategy has to run even when a bar is late). None = the first decision of that close
    pub stale: bool,                                   // the bar judged now closed before this program started (live.rs) — the signal price has passed, so bar-signal engines do not enter (12-27 user decision 1)
    pub hold: Option<String>,                          // a mismatch found by the check at start — blocks only new entries until a restart finds it right (live.rs)
}

/// What exists only when running all the time: source of quotes (None = past prices, for tests with a virtual clock) · the growing price store (None = not opened again) · limits shared by the account.
pub struct Live { pub quotes: Option<Quotes>, pub store: Option<PathBuf>, pub limits: Arc<Mutex<Limits>>,
                  pub lease: Option<(String, String)>, pub lost: std::cell::Cell<bool> }      // (engine, owner) — to check right before an order · the seat was lost

/// A bar series an engine reads.
#[derive(Clone, Debug)]
pub struct Series { pub id: String, pub venue: String, pub market: String, pub base: String, pub tf: String }

impl Ctx {
    /// An empty environment with only wallet and risk (no prices, ledger or live part) — whoever builds it fills in what it needs.
    pub fn bare(wallet: SpotWallet, risk: Risk) -> Self {
        Ctx { clock: SimClock::new(0.0), market: HistMarket::new(), stores: HashMap::new(), minutes: HashMap::new(), wallet, perps: HashMap::new(), risk, half_spread: 0.0, depth_usd: 0.0,
              trades: vec![], ledger: None, live: None, funding: HashMap::new(), funding_gaps: Default::default(), arrived: None, broken: None, notes: vec![], waits: vec![], unsold: vec![], venue: None, why: Default::default(), entry_block: None, stale: false, hold: None, spots: HashMap::new(), krws: HashMap::new(), also: HashMap::new(), fx: None, minute_files: HashMap::new() }
    }
    /// A condition just compared (live only): for whom (who), which condition (what), its value now v and the limit line. side = 1 met on the buy side · -1 met on the sell side · 2 both · 0 not met. Looking at the same condition again replaces its value.
    pub fn saw(&self, who: &str, what: &str, v: f64, line: f64, side: i8) {
        if self.live.is_none() { return }
        let mut w = self.why.borrow_mut();
        w.retain(|x| x["who"] != who || x["what"] != what);
        w.push(serde_json::json!({"who": who, "what": what, "v": v, "line": line, "side": side}));
    }
    /// Something a person has to know. Unlike a fault it does not block trading.
    pub fn tell(&mut self, msg: String) {
        eprintln!("alert: {msg}");
        if self.notes.len() >= 10 { self.notes.remove(0); }
        self.notes.push((self.clock.time(), msg));
    }
    /// Spot wallet of this engine: its own if one was registered, else the one of ctx (a single engine).
    pub fn spot(&mut self, engine: &str) -> &mut SpotWallet { match self.spots.get_mut(engine) { Some(w) => &mut w.0, None => &mut self.wallet } }
    pub fn perp(&mut self, engine: &str) -> Res<&mut PerpWallet> { self.perps.get_mut(engine).map(|w| &mut w.0).ok_or_else(|| format!("{engine}: no futures wallet")) }
    /// Registers an entry: memory (for the limits) + ledger.
    pub fn register_open(&mut self, pid: &str, engine: &str, symbol: &str, size: f64, sector: &str, state: &Value) -> Res<()> {
        self.register_open_as("directional", pid, engine, symbol, size, sector, state, &[])
    }
    /// slots = strategy state slots that change with it (one transaction).
    #[allow(clippy::too_many_arguments)]
    pub fn register_open_as(&mut self, trade_type: &str, pid: &str, engine: &str, symbol: &str, size: f64, sector: &str, state: &Value, slots: &[(&str, Value)]) -> Res<()> {
        self.usable()?;
        self.risk.register_open(pid, engine, symbol, size);
        let r = match &self.ledger { Some((l, _)) => l.register_open(pid, engine, symbol, trade_type, size, &iso_naive(self.clock.us()), sector, state, self.wallets(engine), slots), None => Ok(()) };
        self.written(r)
    }
    /// All wallets this engine holds (slot name, state now) — the spot wallet of ctx when none was registered for it.
    fn wallets(&self, engine: &str) -> Vec<(&str, Value)> {
        let mut v: Vec<(&str, Value)> = [&self.krws, &self.spots].iter().filter_map(|m| m.get(engine)).map(|(w, k)| (k.as_str(), w.to_json())).collect();
        if let Some((w, k)) = self.perps.get(engine) { v.push((k, w.to_json())) }
        if v.is_empty() { v.push((self.ledger.as_ref().map_or("", |l| &l.1), self.wallet.to_json())) }
        v
    }
    /// Saves wallets, strategy state and position state together without a trade (transfer between wallets, a close of which only one leg went through). Failed = start again from the ledger.
    pub fn save_all(&mut self, engine: &str, slots: &[(&str, Value)], pos: Option<(&str, &Value)>) -> Res<()> {
        self.usable()?;
        let r = match &self.ledger { Some((l, _)) => l.save_all(self.wallets(engine), slots, pos), None => Ok(()) };
        self.written(r)
    }
    /// When a write to the ledger fails, only the memory is ahead → write nothing more, end, and start again from the ledger (a failed write rolls back, so both files are as before it).
    pub(crate) fn usable(&self) -> Res<()> { self.broken.as_ref().map_or(Ok(()), |e| Err(e.clone())) }
    pub(crate) fn written(&mut self, r: Res<()>) -> Res<()> { if let Err(e) = &r { self.broken = Some(format!("{UNSAVED}: {e}")) } r }
    /// Records a close: books it in capital and engine book → fills capital_after into the row and sends it to the ledger.
    pub fn record_close(&mut self, engine: &str, pid: &str, pnl: f64, row: Value) -> Res<()> { self.record_close_with(engine, pid, pnl, row, &[]) }
    /// Records a close together with the strategy state slots that change with it.
    pub fn record_close_with(&mut self, engine: &str, pid: &str, pnl: f64, mut row: Value, slots: &[(&str, Value)]) -> Res<()> {
        self.settle()?;
        row["capital_after"] = self.risk.record_close(pid, pnl).ok_or("a position that is not in the ledger")?.into();
        self.write_row(engine, pid, row, slots)
    }
    /// P&L without a position (rebalancing), together with the wallets and strategy slots that change with it.
    #[allow(clippy::too_many_arguments)]
    pub fn record_adjustment(&mut self, engine: &str, label: &str, coin: &str, pnl: f64, size: f64, meta: Value, slots: &[(&str, Value)]) -> Res<()> {
        self.settle()?;
        let (at, cap) = (iso_naive(self.clock.us()), self.risk.adjust(engine, pnl, self.also.get(engine).is_some_and(|a| a == label)));
        self.write_row(engine, "", serde_json::json!({"engine": label, "symbol": coin, "trade_type": "adjustment", "size_usd": size, "pnl_usd": pnl, "capital_after": cap, "opened_at": at, "closed_at": at,
                                                      "quantity": null, "instrument_id": null, "asset_class": null, "venue": null, "currency": null, "metadata": meta}), slots)
    }
    /// Before recording: no earlier save failed, and the total capital includes the P&L of the engines in other processes.
    fn settle(&mut self) -> Res<()> {
        self.usable()?;
        if let (Some(_), Some((l, _))) = (&self.live, &self.ledger) {                                            // with the P&L of engines in other processes
            let t = l.total_pnl();
            if let Err(e) = &t { self.written(Err(e.clone()))? }
            self.risk.sync_total(t?);
        }
        Ok(())
    }
    fn write_row(&mut self, engine: &str, pid: &str, row: Value, slots: &[(&str, Value)]) -> Res<()> {
        let r = match &self.ledger { Some((l, _)) => l.record_close(pid, &row, self.wallets(engine), slots), None => Ok(()) };
        self.written(r)?;
        self.trades.push(row);
        Ok(())
    }
    /// Restoring after a restart: capital, engine book, open positions, wallets. Returns the engine's own positions (for Engine::restore).
    pub fn restore(&mut self, engine: &str, since: &str) -> Res<Vec<RestoredOpen>> {
        let Some((l, k)) = &self.ledger else { return Ok(vec![]) };
        let lost = l.orders_reset(engine)?;
        if lost > 0 { eprintln!("{engine}: {lost} unfinished orders — not in the wallet, closed as 'not sent'") }
        let r = l.restore(engine, self.also.get(engine).map_or(engine, |a| a.as_str()), since)?;
        // stop when a wallet slot that was in use has vanished — writing it anew below with the amount of the spec would silently wipe out its P&L and balance, and from the next start on there would be no trace
        let mut keys: Vec<&str> = self.perps.get(engine).into_iter().map(|x| x.1.as_str()).chain([&self.krws, &self.spots].into_iter().filter_map(|m| m.get(engine)).map(|x| x.1.as_str())).collect();
        if keys.is_empty() { keys.push(k) }
        let gone = keys.iter().filter_map(|k| match l.state(k) { Ok(Some(_)) => None, Ok(None) => Some(Ok(*k)), Err(e) => Some(Err(e)) }).collect::<Res<Vec<_>>>()?;
        if !gone.is_empty() && (gone.len() < keys.len() || l.used(engine, since)?) { return Err(format!("{engine}: a wallet in use has vanished {gone:?} — not starting with a new one (restore it from a copy, then again)")) }
        self.risk.restore(engine, r.total_pnl, r.engine_pnl, &r.open);
        let mut any = false;
        if let Some((w, key)) = self.perps.get_mut(engine) {
            any = true;
            match l.state(key)? { Some(v) => w.load(&v)?, None => l.save_state(key, &w.to_json())? }
        }
        for m in [&mut self.krws, &mut self.spots] {
            let Some((w, key)) = m.get_mut(engine) else { continue };
            any = true;
            match l.state(key)? { Some(v) => w.load(&v).map_err(|e| format!("wallet {key}: {e}"))?, None => l.save_state(key, &w.to_json())? }
        }
        if !any { match l.state(k)? { Some(v) => self.wallet.load(&v).map_err(|e| format!("wallet {k}: {e}"))?, None => l.save_state(k, &self.wallet.to_json())? } }
        let mine: Vec<RestoredOpen> = r.open.into_iter().filter(|o| o.engine == engine).collect();
        self.hold = self.mismatch(engine, &mine);
        if let Some(w) = self.hold.clone() { self.tell(format!("{engine}: {w} — new entries blocked (exits go on), needs a check")) }
        Ok(mine)
    }
    /// Check at start (M88.1): do the holdings in the ledger and the futures wallet of this engine disagree. The book is not wiped because the wallet lacks something (not reported ≠ no position) — a person decides.
    /// shortcut: spot balances (coin quantities) are not looked at, dust from fees is mixed in and needs a rule of its own — add it before live (M17).
    fn mismatch(&self, engine: &str, rows: &[RestoredOpen]) -> Option<String> {
        let (w, _) = self.perps.get(engine)?;
        let (mut want, mut blank) = (vec![], vec![]);
        for o in rows {
            let v: Value = o.state.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();      // when unreadable, it shows below as a missing position id
            if !v["short_fill"].is_null() { continue }                                                           // a hedged holding whose short is closed already, only the spot is left
            match ["futures_position_id", "short_position_id"].iter().find_map(|k| v[*k].as_str().filter(|x| !x.is_empty())) { Some(id) => want.push(id.to_string()), None => blank.push(&o.symbol) }
        }
        let (held, gone) = (w.ids(), w.liquidated_ids());                                                        // for liquidated ones the engine closes the ledger at its next check
        let lost: Vec<&String> = want.iter().filter(|x| !held.contains(x) && !gone.contains(x)).collect();
        let odd: Vec<&String> = held.iter().filter(|x| !want.contains(x)).collect();
        let say = |what: &str, v: Vec<&String>| (!v.is_empty()).then(|| format!("{what}: {v:?}"));
        let all: Vec<String> = [say("not in the wallet", lost), say("only in the wallet", odd), say("the ledger lacks the wallet's position id", blank)].into_iter().flatten().collect();
        (!all.is_empty()).then(|| format!("start-up reconciliation does not match: {}", all.join("; ")))
    }
    fn quotes(&self) -> Option<&Quotes> { self.live.as_ref().and_then(|l| l.quotes.as_ref()) }
    /// The order book now: live = the market data service, replay = a made one (HistoricalMarket.get_orderbook).
    /// Not received = an empty book (like the Python get_orderbook) → an entry is skipped, a close is tried again.
    pub fn book(&self, inst_id: &str, sym: &str) -> (Vec<Level>, Vec<Level>) {
        match self.quotes() {
            Some(q) => match q.book(inst_id) {
                Ok(b) if self.still_mine() => b,
                Ok(_) => (vec![], vec![]),
                Err(e) => { eprintln!("order book not received: {e}"); (vec![], vec![]) }
            },
            None => synthetic_book(self.market.price_at(sym, self.clock.time()), self.half_spread, self.depth_usd),
        }
    }
    /// Order book for a futures order. None = no order may go out now (seat lost, or could not check). When the book is not received it is empty → the wallet fills at the last price (the Python paper wallet looked at the spot book first — only symbols known to have a perpetual come here).
    pub fn order_book(&self, inst_id: &str, sym: &str) -> Option<(Vec<Level>, Vec<Level>)> {
        self.try_book(inst_id, sym).unwrap_or_else(|e| { eprintln!("order book not received — using the last price: {e}"); Some((vec![], vec![])) })
    }
    /// The same book, but with the reason when it was not received — for entries, which must tell "not received now" (Err) from "received but empty = cannot be traded".
    #[allow(clippy::type_complexity)]
    pub fn try_book(&self, inst_id: &str, sym: &str) -> Res<Option<(Vec<Level>, Vec<Level>)>> {
        let Some(q) = self.quotes() else { return Ok(Some(self.book(inst_id, sym))) };
        let b = q.book(inst_id);
        if !self.still_mine() { return Ok(None) }
        b.map(Some)
    }
    /// Every order comes after book() → renew the lease right where the book arrives (one book can take 12 seconds, so a single bar can outlast the lease).
    /// Lost or could not check = an empty book = no order. The loss stays in `lost` and the loop ends.
    fn still_mine(&self) -> bool {
        let Some(Live { lease: Some((e, o)), lost, .. }) = &self.live else { return true };
        if lost.get() { return false }
        match self.ledger().and_then(|l| l.lease_renew(e, o, crate::ledger::now_s())) {
            Ok(true) => true,
            Ok(false) => { lost.set(true); eprintln!("{e}: check just before the order — lease lost, no order sent"); false }
            Err(x) => { eprintln!("lease check just before the order failed, no order sent: {x}"); false }
        }
    }
    /// Seconds the market data service has been away (replay = 0).
    pub fn md_down_s(&self) -> f64 { self.quotes().map_or(0.0, |q| q.down_s()) }
    /// On every heartbeat — an engine that holds nothing asks for no prices and would not notice the outage.
    pub fn md_pulse(&self) { if let Some(q) = self.quotes() { q.pulse() } }
    /// Right before a bar decision — if a service that is back still counted as away and blocked entries, the buys of that bar would be missed (it is judged only once).
    pub fn md_look(&self) { if let Some(q) = self.quotes() { q.look() } }
    /// Start of a round — what is held now (asked for directly even while the exchange blocks us). Returns whether to run this round (must = cannot be put off).
    #[must_use]
    pub fn hold(&self, ids: impl Iterator<Item = String>, must: bool) -> bool { self.quotes().is_none_or(|q| q.round(ids, must)) }
    /// Are prices visible, before the seat is taken (held = holdings in the ledger — with some, we ask even while the exchange blocks us). None = a resting round, not asked → that is not "nothing seen", the previous answer stands.
    pub fn sees_before(&self, eng: &dyn Engine, held: &[String]) -> Option<Res<()>> {
        let s = eng.probe(held);
        self.hold(s.iter().filter(|_| !held.is_empty()).map(|x| x.id.clone()), false).then(|| self.sees_any(&s))
    }
    /// KRW per USD. Replay = the rate published by then, live = the market data service (the same function the old Python engine used).
    pub fn fx(&self) -> Res<f64> {
        match self.quotes() { Some(q) => q.fx(), None => self.fx.as_ref().and_then(|t| t.at(self.clock.us())).filter(|r| *r > 0.0).ok_or_else(|| "no exchange rate".into()) }
    }
    /// Price for the tick watch.
    pub fn price(&self, inst_id: &str, sym: &str) -> Res<f64> {
        match self.quotes() { Some(q) => q.price(inst_id), None => self.market.price_at(sym, self.clock.time()).filter(|p| *p > 0.0).ok_or_else(|| format!("{sym} no price")) }
    }
    /// Funding settlements for deciding (rate ranking, signals). Not received = an empty list and a log line. To settle a close use funding_try.
    pub fn funding(&self, inst_id: &str, sym: &str, start_ms: i64, end_ms: i64) -> Vec<(i64, f64)> {
        self.funding_try(inst_id, sym, start_ms, end_ms).unwrap_or_else(|e| { eprintln!("funding not received: {e}"); vec![] })
    }
    /// For settling a close: hands back what went wrong, so that the caller knows. The caller still closes with an empty list (funding 0) — a close is not put off, as in the Python core/exec/venue.funding_pnl —
    /// and tells it through funding_lost once the fill is certain.
    pub fn funding_try(&self, inst_id: &str, sym: &str, start_ms: i64, end_ms: i64) -> Res<Vec<(i64, f64)>> {
        match self.quotes() {
            Some(q) => q.funding(inst_id, start_ms, end_ms),
            None => {
                let v = self.funding.get(sym).map_or(&[][..], |v| v);
                let asked = end_ms.min(self.clock.now_ms());
                let last = v.last().map_or(start_ms, |x| x.0);                                       // without any data the empty stretch begins where the question began
                if asked > last + FUNDING_GAP_MS {
                    let mut g = self.funding_gaps.borrow_mut();
                    let seen = g.entry(format!("{}:{sym}", inst_id.split(':').next().unwrap_or("").to_lowercase())).or_insert((last, asked));
                    seen.1 = seen.1.max(asked);
                }
                Ok(v.iter().filter(|(t, _)| start_ms <= *t && *t <= asked).copied().collect())       // a live exchange does not give settlements still to come either
            }
        }
    }
    /// Tells a person that a trade was settled without the funding history — its P&L (wallet, ledger) lacks the funding.
    pub fn funding_lost(&mut self, engine: &str, sym: &str, fund: &Res<Vec<(i64, f64)>>) {
        if let Err(e) = fund { self.tell(format!("{engine}: {sym} settled with funding 0 because the funding history could not be fetched — funding is missing from this trade's P&L ({e})")) }
    }
    /// Live: can price and order book be had now for at least one symbol. One that is cut off must not blind us for the rest — "cannot see" only when all are (the error = the last reason) (prices come over a WebSocket, order books by request, so one of the two can die alone).
    pub fn sees_any(&self, series: &[Series]) -> Res<()> {
        let (Some(q), mut last) = (self.quotes(), Ok(())) else { return Ok(()) };
        for s in series { last = q.price(&s.id).and_then(|_| q.book(&s.id)).map(|_| ()); if last.is_ok() { break } }
        last
    }
    /// Records a blocked entry (risk_blocks — read by the screens, the desk and the daily report). If that fails it is only logged.
    fn blocked(&self, engine: &str, coin: &str, size: f64, layer: &str, code: &str) {
        eprintln!("entry blocked {coin} {size}: {code}");
        let Some((l, _)) = &self.ledger else { return };
        if let Err(e) = l.record_block(&iso_naive(self.clock.us()), engine, layer, &format!("{coin} ${size:.2}: {code}"), code) { eprintln!("recording the block failed: {e}") }
    }
    pub fn ledger(&self) -> Res<&Ledger> { self.ledger.as_ref().map(|l| &l.0).ok_or_else(|| "no ledger".into()) }
    pub fn engine_paused(&self, engine: &str) -> Res<bool> { self.ledger()?.engine_paused(engine) }

    /// May this entry go ahead. Replay = the risk manager inside, live = positions per engine (inside) + limits shared by the account (from the ledger). Returns the reservation number when it passes (live).
    pub fn allow(&mut self, engine: &str, coin: &str, size: f64) -> Res<Option<Option<u64>>> {
        if self.waiting(engine) { self.blocked(engine, coin, size, "layer_0", "ORDER_UNKNOWN"); return Ok(None) }      // no new buying while the result of the last order is unknown
        let now = self.clock.time();
        let Some(l) = &self.live else { return Ok((self.risk.allow_trade(engine, coin, size, now) == Decision::Allow).then_some(None)) };
        if self.risk.strategy_full(engine) { self.blocked(engine, coin, size, "layer_2", "STRATEGY_POSITIONS_EXCEEDED"); return Ok(None) }
        let a = l.limits.lock().unwrap_or_else(|p| p.into_inner()).handle(&serde_json::json!({"op": "reserve", "engine": engine, "coin": coin, "notional": size, "now": now, "ttl": RESERVE_S}).to_string());
        if a["ok"] == true { return Ok(Some(a["lease"].as_u64())) }
        self.blocked(engine, coin, size, "layer_0", a["code"].as_str().unwrap_or("BAD_REQUEST"));
        Ok(None)
    }
    /// Lets the reservation go (filled = it is in the ledger already, failed = released).
    /// With an order of unknown result it is left to expire (RESERVE_S) — letting it go would allow another engine to buy past the limit of that coin meanwhile.
    pub fn end_reservation(&self, lease: Option<u64>) {
        if !self.waits.is_empty() { return }
        if let (Some(l), Some(id)) = (&self.live, lease) {
            l.limits.lock().unwrap_or_else(|p| p.into_inner()).handle(&serde_json::json!({"op": "commit", "lease": id, "now": self.clock.time()}).to_string());
        }
    }
    /// Is the last bar closed by close_ms stored for every series (whatever its interval) (live = opens the store again).
    pub fn bars_ready(&mut self, series: &[Series], close_ms: i64, now: f64) -> Res<bool> {
        if let Some(root) = self.live.as_ref().and_then(|l| l.store.clone()) {
            let mut bad: Vec<String> = vec![];             // when the file of one symbol is broken the others still read their new bars — stopping would skip even the exits of sound holdings
            for s in series {
                let key = (s.id.clone(), s.tf.clone());
                match BarStore::open(&root, &s.venue, &s.market, &s.base, &s.tf) { Ok(b) => { self.stores.insert(key, b); } Err(e) => { self.stores.remove(&key); bad.push(e) } }      // keeping the one opened before would mean judging on wrong values (the bar before its correction)
            }
            if !bad.is_empty() { return Err(bad.join(" · ")) }
        }
        Ok(self.late(series, close_ms, now).is_empty())
    }
    /// The series whose bar has not come yet.
    pub fn late(&self, series: &[Series], close_ms: i64, now: f64) -> Vec<String> {
        series.iter().filter(|s| !self.stores.get(&(s.id.clone(), s.tf.clone())).is_some_and(|b| b.has(close_ms.div_euclid(b.step) * b.step - b.step, (now * 1000.0) as i64))).map(|s| format!("{} {}", s.id, s.tf)).collect()
    }
    /// Is this a series to judge now — if judging again also looked at the symbols that came in time, the same signal would buy twice.
    pub fn fresh(&self, inst_id: &str, tf: &str) -> bool { self.arrived.as_ref().is_none_or(|v| v.iter().any(|x| *x == format!("{inst_id} {tf}"))) }
    /// Replay: when the bars of that close came that were past the deadline, and which series (only those that came before the next close).
    fn arrivals(&self, series: &[Series], close: i64, bar_s: i64) -> Vec<(f64, String)> {
        let ms = close * 1000;
        series.iter().filter_map(|s| {
            let b = self.stores.get(&(s.id.clone(), s.tf.clone()))?;
            let at = b.came(ms.div_euclid(b.step) * b.step - b.step).filter(|a| *a > ms + crate::store::LATE_WAIT_MS && *a < ms + bar_s * 1000)?;
            Some(((at + 1) as f64 / 1e3, format!("{} {}", s.id, s.tf)))      // +1 ms = so that the bar is visible even after the rounding to seconds
        }).collect()
    }
    /// Time of the order book = SimClock.utcnow (microseconds).
    pub fn ts_us(&self) -> i64 { self.clock.us() }
    /// Bars of the price store (ReplayBars.candles: same waiting rule as live, a window of n bars).
    /// A series whose file cannot be opened live = no bars (only that symbol is not judged — live.rs tells it from the error of bars_ready). Making it an error would stop new entries of the whole engine until a restart because of one symbol. In a replay it is missing data, so it stops.
    pub fn store(&self, inst_id: &str, tf: &str) -> Res<Option<&BarStore>> {
        match self.stores.get(&(inst_id.to_string(), tf.to_string())) {
            None if self.live.is_none() => Err(format!("no such series in the price store: {inst_id} {tf}")),
            st => Ok(st),
        }
    }
    pub fn candles(&self, inst_id: &str, tf: &str, n: i64) -> Res<Vec<Bar>> { Ok(self.store(inst_id, tf)?.map_or(vec![], |st| st.view(self.clock.now_ms(), n))) }
}

/// Past FX rate (the old replay loader's fx_provider): Naver = last rate of the KST business day before, for the time before that Yahoo (up to what was collected at 23:50 UTC). (day, close) by date.
pub struct FxTable { pub naver: Vec<(i64, f64)>, pub yahoo: Vec<(i64, f64)> }
impl FxTable {
    pub fn at(&self, us: i64) -> Option<f64> {
        const DAY: i64 = 86_400_000_000;
        let last = |t: &[(i64, f64)], day: i64| { let i = t.partition_point(|x| x.0 <= day); (i > 0).then(|| t[i - 1].1) };
        last(&self.naver, (us + 9 * 3_600_000_000).div_euclid(DAY) - 1).or_else(|| last(&self.yahoo, (us - (24 * 60 - 10) * 60_000_000).div_euclid(DAY)))
    }
}

pub struct GuardTarget { pub pid: String, pub inst_id: String, pub symbol: String, pub pos: Pos }

pub const CONTROL_S: f64 = 10.0;        // coordinator control_poll_interval
const HOLE_S: f64 = 300.0;               // replay: stop when 1-minute bars are missing longer than this right after an entry or at the end of a holding (same as the 5 missing minutes of inputs::gap in at-engines — when it was 1 hour, an entry went in at the price of 30 minutes later)
pub const MARGIN_S: f64 = 60.0;         // coordinator margin_check_interval_s
pub const TRANSFER_POLL_S: f64 = 5.0;   // the old Python engine's _wait_for_deposit
pub const UNSAVED: &str = "could not save a fill — starting again from the ledger";
/// Longer than the worst case from the reservation to the ledger (one leg: price and book 24 seconds + three ledger writes × 30 seconds = 114 seconds). Two legs with a transfer can take longer — then the limit is only loose for a moment. It is let go as soon as the entry is done (end_reservation), so this is a safety net.
const RESERVE_S: f64 = 120.0;

pub trait Engine {
    fn name(&self) -> &str;
    fn bar_seconds(&self) -> i64;
    fn on_bar_close(&mut self, cx: &mut Ctx) -> Res<()>;
    fn series(&self) -> Vec<Series>;
    /// Symbols for which to check price and order book before taking the seat (default = all). An engine with many symbols gives a few and what it holds — every symbol costs a request for its book.
    /// held = coins of this engine open in the ledger. Called before restoring, when the engine's own list of holdings is still empty.
    fn probe(&self, _held: &[String]) -> Vec<Series> { self.series() }
    /// Holdings with a stop line (fixed_tick) — made anew each time (like the Python guard_pos, they carry no state of the watch).
    fn guard_targets(&self) -> Vec<GuardTarget>;
    fn guard_close(&mut self, cx: &mut Ctx, pid: &str, reason: Reason) -> Res<()>;
    /// On every live tick (after the watch). Default = nothing to do.
    fn on_tick(&mut self, _cx: &mut Ctx) -> Res<()> { Ok(()) }
    /// (instrument id, symbol) of holdings without a tick watch — the live loop looks whether their prices come (when all stay away it hands over to the second program).
    fn held(&self) -> Vec<(String, String)> { vec![] }
    /// Every minute live: checks the futures wallet for a cross liquidation (settles it at once). Returns the margin state (shape of the Python margin_status), None when there are no futures.
    fn margin(&mut self, _cx: &mut Ctx) -> Res<Option<Value>> { Ok(None) }
    /// An engine that judges entries on every tick, not per bar. Replay = every time of the price path.
    fn continuous(&self) -> bool { false }
    /// On every tick while an order's result is unknown: calls the halted entry or close again (Ctx::send asks instead of sending anew).
    fn redo(&mut self, _cx: &mut Ctx) -> Res<()> { Ok(()) }
    /// Waiting for a transfer — meanwhile the rest of this engine stands still and on_tick only checks the arrival (in a replay in steps of 5 virtual seconds).
    fn waiting(&self) -> bool { false }
    /// It wants to close but cannot send the order (prices come, only the order book is missing) — when that lasts the loop tells it.
    fn blocked(&self, _now: f64) -> bool { false }
    /// About every 10 seconds (control of the old coordinator): rebalancing.
    fn control(&mut self, _cx: &mut Ctx, _now: f64) -> Res<()> { Ok(()) }
    fn open_ids(&self) -> Vec<String>;
    /// Restart: engine_state of the ledger's open_positions → the engine's positions (restore_generic in Python).
    fn restore(&mut self, rows: &[RestoredOpen]) -> Res<()>;
    /// Restart: what else carries on from the ledger besides positions (wins in a row, events already handled). Called before restore.
    fn resume(&mut self, _l: &Ledger) -> Res<()> { Ok(()) }
    /// Rows still open (engine, symbol, opened_at, size_usd of the ledger's open_positions).
    fn open_rows(&self) -> Vec<Value>;
}

/// Log of the 1-minute watch (guard_log): (time, engine, pid, reason, fill price).
pub type GuardLog = Vec<(f64, String, String, &'static str, f64)>;

pub struct Driver {
    pub close_delay: f64,
    gopen: HashMap<(usize, String), f64>,    // when the watch began (the event at which the position first appeared)
    gidx: HashMap<(usize, String), usize>,   // index of the next 1-minute bar to look at
    pub guard_log: GuardLog,
    pub guard_gaps: Vec<(String, String, f64, f64)>,
}

impl Driver {
    pub fn new(close_delay: f64) -> Self {
        Driver { close_delay, gopen: HashMap::new(), gidx: HashMap::new(), guard_log: vec![], guard_gaps: vec![] }
    }

    pub fn run(&mut self, engines: &mut [Box<dyn Engine>], cx: &mut Ctx, start: f64, end: f64) -> Res<()> {
        cx.clock.set(start);
        if engines.iter().any(|e| e.continuous()) { return self.run_ticks(engines, cx, start, end) }
        let mut last: Vec<i64> = engines.iter().map(|e| bar_index(start, e.bar_seconds(), self.close_delay)).collect();
        let mut times: Vec<f64> = engines.iter().flat_map(|e| crate::clock::bar_times(start, end, e.bar_seconds(), self.close_delay)).collect();
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        times.dedup();
        for (k, e) in engines.iter().enumerate() {                 // restored holdings = watched from the start time
            for pid in e.open_ids() { self.gopen.insert((k, pid), start); }
        }
        let mut late: Vec<(f64, usize, String)> = vec![];           // bars that will come after the deadline (time, engine, series) — judged when they come, as in real time
        for (k, e) in engines.iter().enumerate() { late.extend(cx.arrivals(&e.series(), last[k] * e.bar_seconds(), e.bar_seconds()).into_iter().filter(|x| x.0 >= start).map(|(at, s)| (at, k, s))) }
        for t in times {
            self.late(engines, cx, &mut late, t)?;
            self.guard(engines, cx, t)?;
            cx.clock.set(t);
            for (k, e) in engines.iter_mut().enumerate() {
                let cur = bar_index(t, e.bar_seconds(), self.close_delay);
                if cur > last[k] {
                    last[k] = cur;
                    e.on_bar_close(cx)?;
                    late.extend(cx.arrivals(&e.series(), cur * e.bar_seconds(), e.bar_seconds()).into_iter().map(|(at, s)| (at, k, s)));
                }
            }
            for (k, e) in engines.iter().enumerate() {
                for pid in e.open_ids() { self.gopen.entry((k, pid)).or_insert(t); }
            }
        }
        self.late(engines, cx, &mut late, end)?;
        self.guard(engines, cx, end)
    }

    /// Judges the late bars that came before t, in the order they came.
    fn late(&mut self, engines: &mut [Box<dyn Engine>], cx: &mut Ctx, late: &mut Vec<(f64, usize, String)>, t: f64) -> Res<()> {
        while let Some((at, k)) = late.iter().map(|x| (x.0, x.1)).min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))).filter(|x| x.0 < t) {
            let (now, rest): (Vec<_>, Vec<_>) = std::mem::take(late).into_iter().partition(|x| x.0 == at && x.1 == k);
            *late = rest;
            self.guard(engines, cx, at)?;
            cx.clock.set(at);
            cx.arrived = Some(now.into_iter().map(|x| x.2).collect());
            let r = engines[k].on_bar_close(cx);
            cx.arrived = None;
            r?;
            for pid in engines[k].open_ids() { self.gopen.entry((k, pid)).or_insert(at); }
        }
        Ok(())
    }

    /// Engines that judge on every tick (a pair): every time of the price path → on_tick engine by engine → the periodic jobs of the coordinator (margin check → rebalancing).
    fn run_ticks(&mut self, engines: &mut [Box<dyn Engine>], cx: &mut Ctx, start: f64, end: f64) -> Res<()> {
        if engines.iter().any(|e| !e.continuous()) { return Err("tick engines and bar engines cannot be mixed in one replay".into()) }
        let (mut control, mut margin) = (start, 0.0);
        for t in cx.market.path_times().into_iter().filter(|t| start <= *t && *t <= end) {
            let t = t.max(cx.clock.time());                         // time that passed while waiting for a transfer — the clock is not turned back
            cx.clock.set(t);
            for e in engines.iter_mut() {
                e.on_tick(cx)?;
                while e.waiting() { cx.clock.advance(TRANSFER_POLL_S); e.on_tick(cx)? }
            }
            if t - control < CONTROL_S { continue }
            control = t;
            if t - margin >= MARGIN_S { margin = t; for e in engines.iter_mut() { e.margin(cx)?; } }
            for e in engines.iter_mut() { e.control(cx, t)? }
        }
        Ok(())
    }

    /// driver._guard_minutes(t): for each position the 1-minute bars finished since the last look up to t−60, until its first exit; exits in the order of the ends of their minutes.
    fn guard(&mut self, engines: &mut [Box<dyn Engine>], cx: &mut Ctx, t: f64) -> Res<()> {
        let mut hits: Vec<(f64, usize, String, String, at_core::guard::Exit)> = vec![];
        let held: std::collections::HashSet<String> = engines.iter().flat_map(|e| e.guard_targets()).map(|g| g.symbol).collect();
        for x in &held {
            if cx.minutes.contains_key(x) { continue }
            let Some(files) = cx.minute_files.get(x) else { continue };
            let m = crate::data::read_minutes(files)?;
            if cx.minutes.len() >= 8 { cx.minutes.retain(|k, _| held.contains(k)) }      // memory: drop symbols not held now
            cx.minutes.insert(x.clone(), m);
        }
        for (k, e) in engines.iter().enumerate() {
            for g in e.guard_targets() {
                let key = (k, g.pid.clone());
                let Some(&ent) = self.gopen.get(&key) else { continue };
                let m = cx.minutes.get(&g.symbol).ok_or_else(|| format!("no 1-minute bars: {} — a replay with minute watching does not run over a span without data", g.symbol))?;
                let t0 = &m.t;
                let mut p = g.pos;
                p.entered_at = Some(ent);
                let i = match self.gidx.get(&key) {
                    Some(&i) => i,
                    None => {
                        let i = t0.partition_point(|&x| x < (ent / 60.0).floor() * 60.0);
                        if i >= t0.len() || t0[i] - ent > HOLE_S { return Err(format!("outside the 1-minute bars: {} entry {ent}", g.symbol)) }
                        i
                    }
                };
                let i1 = t0.partition_point(|&x| x <= t - 60.0);
                if i1 >= t0.len() && t - (t0[t0.len() - 1] + 60.0) > HOLE_S {
                    return Err(format!("1-minute bars ended: {} held, data ends {}, event at {t}", g.symbol, t0[t0.len() - 1]));
                }
                for j in i..i1 {
                    if j > i && t0[j] - t0[j - 1] > 3600.0 { self.guard_gaps.push((e.name().into(), g.pid.clone(), t0[j - 1], t0[j])) }
                    let bar = GBar { t: t0[j], o: m.o[j], h: m.h[j], l: m.l[j], c: m.c[j] };
                    if let Some(ex) = evaluate_minute(&mut p, &bar, None).map_err(|e| format!("{e:?}"))? {
                        hits.push((t0[j] + 59.999, k, g.pid.clone(), g.symbol.clone(), ex));
                        break;
                    }
                }
                self.gidx.insert(key, i.max(i1));
            }
        }
        hits.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());        // stable sort = within a minute by engine and position
        for (ts, k, pid, sym, ex) in hits {
            cx.clock.set(ts);
            cx.market.overrides.insert(sym.clone(), ex.price);
            let r = engines[k].guard_close(cx, &pid, ex.reason);
            cx.market.overrides.remove(&sym);
            r?;
            self.guard_log.push((ts, engines[k].name().to_string(), pid, ex.reason.as_str(), ex.price));
        }
        Ok(())
    }
}

/// Python datetime.isoformat(): naive = "YYYY-MM-DDTHH:MM:SS[.ffffff]", aware (UTC) = with "+00:00" at the end.
pub fn iso_naive(us: i64) -> String { at_core::fill::py_naive_str(us).replacen(' ', "T", 1) }
pub fn iso_utc(us: i64) -> String { format!("{}+00:00", iso_naive(us)) }

/// Reads isoformat back (naive = UTC, only "+00:00" allowed).
pub fn parse_iso(s: &str) -> Res<i64> {
    let bad = || format!("not a time: {s}");
    let b = s.strip_suffix("+00:00").unwrap_or(s);
    let (b, frac) = b.split_once('.').unwrap_or((b, ""));
    if b.len() != 19 || !b.is_ascii() || frac.len() > 6 { return Err(bad()) }
    let n = |r: std::ops::Range<usize>| b[r].parse::<i64>().map_err(|_| bad());
    let (y, mo, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let yy = if mo <= 2 { y - 1 } else { y };                       // days_from_civil(Howard Hinnant)
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let us: i64 = if frac.is_empty() { 0 } else { format!("{frac:0<6}").parse().map_err(|_| bad())? };
    Ok((days * 86_400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?) * 1_000_000 + us)
}

/// Masks the ids that differ from run to run (the same keys as when the goldens were made) — for comparing.
pub fn mask_ids(v: &mut Value) {
    if let Value::Object(o) = v {
        for (k, x) in o.iter_mut() {
            if matches!(k.as_str(), "position_id" | "short_position_id" | "futures_position_id" | "tx_id") { *x = "<id>".into() } else { mask_ids(x) }
        }
    }
}
