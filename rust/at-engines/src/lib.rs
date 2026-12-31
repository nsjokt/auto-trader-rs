//! The engines and how they are put together — chosen by `strategy` in the spec (table in registry.rs, M107.1).
use at_core::guard::Side;
use at_runtime::limits::Limits;
use at_runtime::perp::{PerpRules, PerpWallet};
use at_runtime::quotes::Quotes;
use at_runtime::replay::{Ctx, Engine, Live, Res};
use at_runtime::risk::{Risk, RiskLimits, L0};
use at_runtime::wallet::SpotWallet;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

pub mod boot;
pub mod directional;
pub mod inputs;
pub mod manual;
pub mod plugin;
pub mod plugins;
pub mod registry;
pub mod spec;
/// Private strategies (M107.2) — present in the operating repository only; build.rs sets `cfg(private)` when the folder is there.
#[cfg(private)]
pub mod private;
#[cfg(private)]
pub use private::*;      // their engine modules keep their old paths (at_engines::<module>)

/// Puts a replay together. Several specs = engines that share one account (order of the list = order at a bar close) — they have to be of the same `group` in the table, and only strategies that take several (`many`).
pub fn build_replay(specs: &[Value], data: &Path) -> Res<(Vec<Box<dyn Engine>>, Ctx)> {
    let replay = |s: &Value| s["strategy"].as_str().and_then(registry::find).and_then(|x| x.replay.as_ref());
    match specs.first().and_then(replay) {
        Some(r) if (r.many || specs.len() == 1) && specs.iter().all(|s| replay(s).is_some_and(|x| x.group == r.group)) => (r.build)(specs, data),
        _ => Err("the spec's strategy is unknown or mixed".into()),
    }
}

/// Puts one live engine together. Bars = the price store (keeps growing), order books and funding = the market data service (md), ledger for the limits = db.
pub fn build_live(spec: &Value, store: &Path, md: &str, db: &Path) -> Res<(Box<dyn Engine>, Ctx)> {
    match spec["strategy"].as_str() {
        Some("manual") => manual::build_live(spec, md, db),
        x => match x.and_then(registry::find).and_then(|s| s.live) {
            Some(f) => f(spec, store, md, db),
            None if !spec["plugin"].is_null() => plugin::build_live(spec, store, md, db),      // a strategy file taken out while its engine held something: watch and close
            None => Err(format!("unknown strategy {x:?}")),
        },
    }
}

/// An engine that runs once a day (US stocks) — at-bot opens it through the table (`daily`), takes it on to that day and saves its wallet file.
pub trait Daily {
    fn advance(&mut self, until: &str) -> Res<usize>;
    fn save(&self) -> Res<()>;
    fn last_done(&self) -> Option<&str>;
    /// What came up on the way that a person should know.
    fn notes(&self) -> &[String];
    /// Summary of the state (for the alive line and the screens).
    fn brief(&self) -> Value;
}
/// drain_only in the config (window of the spec ends at 0): sells all it holds at the close of the next trading day and buys nothing again. Looked at live only, as with the other engines — a replay (open_at) runs the strategy as it is.
pub fn drained(v: &Value) -> bool { v["window"][1] == 0.0 }

/// A list of names in the spec. An error when something in it is not text — left out or kept as an empty name, that symbol would vanish silently.
#[cfg(private)]      // only the private strategies use it (M107.2)
pub(crate) fn names<T: FromIterator<String>>(v: &Value, k: &str) -> Res<T> {
    v[k].as_array().ok_or_else(|| format!("spec has no {k}"))?.iter().map(|x| x.as_str().map(String::from).ok_or_else(|| format!("spec {k}: holds something that is not a name ({x})"))).collect()
}
/// The last price — what a fill uses when one side of the book is empty. When it does not come the reason is told and it is 0 (a wallet does not fill at 0, it rejects).
pub(crate) fn last_px(cx: &Ctx, i: &Inst) -> f64 { cx.price(&i.id, &i.symbol).unwrap_or_else(|e| { eprintln!("last price not received — order book only: {e}"); 0.0 }) }
/// It was time to enter and it did not happen → a person is told (a mere record would look like 'no signal'). While an order's result is still being asked for, nothing is missed yet.
pub(crate) fn missed(cx: &mut Ctx, name: &str, coin: &str, why: &str) { if !cx.waiting(name) { cx.tell(format!("{name}: {coin} entry signal, but not entered — {why}")) } }
pub(crate) const NO_BOOK: &str = "no order book came, or one side is empty";
/// Live: are all bars there that the decision needs (symbol, interval, number). When some are missing, at the end or in between, it is told — the engine then goes on with "no signal", which looks the same on the screens. The decision is not changed.
pub(crate) fn lack(cx: &mut Ctx, name: &str, want: &[(&Inst, &str, i64)]) -> Res<()> {
    if cx.live.is_none() { return Ok(()) }                              // at the beginning of its data a replay is always short
    let mut bad = vec![];
    for (i, tf, n) in want { let have = cx.candles(&i.id, tf, *n)?.len() as i64; if have < *n { bad.push(format!("{} {tf} {have}/{n}", i.base)) } }
    if !bad.is_empty() { cx.tell(format!("{name}: too few bars to decide ({}) — this bar's decision is missing or less exact", bad.join(" · "))) }
    Ok(())
}

/// Work halted by an order of unknown result (position id → what to do). Until the result is there, redo calls the same work again.
#[derive(Clone)]
pub(crate) enum Again<O, R = String> { Open(O), Close(R) }
/// Does all of them even if one fails, then returns the first error — an error of one holding does not block the exits of the others.
pub(crate) fn each<T>(xs: Vec<T>, mut f: impl FnMut(T) -> Res<()>) -> Res<()> { xs.into_iter().fold(Ok(()), |r, x| r.and(f(x))) }
pub(crate) struct Redo<O, R = String>(Vec<(String, Again<O, R>)>);
impl<O: Clone, R: Clone> Redo<O, R> {
    pub fn new() -> Self { Redo(vec![]) }
    pub fn add(&mut self, pid: &str, a: Again<O, R>) { self.0.retain(|x| x.0 != pid); self.0.push((pid.into(), a)) }      // the later reason is right
    /// The close did not work (no order book, ledger locked, fill failed) → again on the next tick for the same reason (live.rs calls redo). Left until the next bar, a strategy on daily bars would simply hold for another day.
    pub fn later(&mut self, cx: &mut at_runtime::replay::Ctx, pid: &str, why: R) { self.add(pid, Again::Close(why)); if !cx.waiting_pid(pid) { cx.unsold.push(pid.into()) } }      // with a closing order of unknown result out, it is not reported as unsold (it would be sold twice)
    /// Only what still waits for a result and the closes that did not work — calling a finished entry again would be a new order.
    pub fn list(&mut self, cx: &mut at_runtime::replay::Ctx) -> Vec<(String, Again<O, R>)> {
        let unsold = std::mem::take(&mut cx.unsold);
        self.0.retain(|x| cx.waiting_pid(&x.0) || unsold.contains(&x.0));
        self.0.clone()
    }
}

// ── shared by the engines (moved out of two engine files, M107.1) ──
#[derive(Clone, Debug)]
pub struct Inst { pub id: String, pub symbol: String, pub venue: String, pub market: String, pub asset_class: String, pub currency: String, pub base: String }

pub(crate) fn f(v: &Value, k: &str) -> Res<f64> { v[k].as_f64().ok_or_else(|| format!("spec has no {k}")) }
pub(crate) fn s(v: &Value, k: &str) -> Res<String> { v[k].as_str().map(String::from).ok_or_else(|| format!("spec has no {k}")) }

/// insts of the spec (name → symbol information).
pub(crate) fn insts(spec: &Value) -> Res<HashMap<String, Inst>> {
    spec["insts"].as_object().ok_or("spec has no insts")?.iter().map(|(c, v)| Ok((c.clone(), Inst {
        id: s(v, "id")?, symbol: s(v, "symbol")?, venue: s(v, "venue")?, market: s(v, "market")?,
        asset_class: s(v, "asset_class")?, currency: s(v, "currency")?, base: s(v, "base")?,
    }))).collect()
}

/// Symbol information written into the ledger with the holding — even when it leaves the config, this brings it back (revive) to be watched and closed.
pub(crate) fn inst_json(i: &Inst) -> Value { json!({"id": i.id, "symbol": i.symbol, "venue": i.venue, "market": i.market, "asset_class": i.asset_class, "currency": i.currency, "base": i.base}) }
/// A symbol taken out of the config while something is still held → brought back from what was written down. true = brought back (only to close, no new entries; user decision 8, 12-27). Without the information nothing changes and the caller makes the error.
pub(crate) fn revive(have: &mut HashMap<String, Inst>, coin: &str, state: &Value) -> bool {
    if have.contains_key(coin) { return false }
    match insts(&json!({"insts": {coin: state["inst"]}})) { Ok(m) => { have.extend(m); true } Err(e) => { eprintln!("{coin}: the ledger has no symbol information — {e}"); false } }
}

/// Makes ctx ready to run all the time (tests on a virtual clock = without quotes and store, on past prices). Ledger for the limits = db.
pub fn go_live(spec: &Value, cx: &mut Ctx, db: &Path, quotes: Option<Quotes>, store: Option<std::path::PathBuf>) -> Res<()> {
    let l = &spec["limits"];
    let lim = L0 { max_orders_per_minute: l["max_orders_per_minute"].as_u64().ok_or("limits")? as usize, max_notional_per_coin_usd: f(l, "max_notional_per_coin_usd")? };
    cx.live = Some(Live { quotes, store, limits: std::sync::Arc::new(std::sync::Mutex::new(Limits::new(db.into(), lim))),
                          lease: None, lost: Default::default() });
    Ok(())
}

/// Wallet, risk and book (no prices).
pub(crate) fn account(spec: &Value, name: &str) -> Res<Ctx> {
    let wallet: BTreeMap<String, f64> = spec["wallet"].as_object().ok_or("wallet")?.iter().map(|(k, _)| Ok((k.clone(), f(&spec["wallet"], k)?))).collect::<Res<_>>()?;
    let l = &spec["limits"];
    let mut risk = Risk::new(f(spec, "initial_capital")?, RiskLimits {
        max_orders_per_minute: l["max_orders_per_minute"].as_u64().ok_or("limits")? as usize,
        max_notional_per_coin_usd: f(l, "max_notional_per_coin_usd")?,
        max_positions_per_strategy: l["max_positions_per_strategy"].as_u64().ok_or("limits")? as usize,
    });
    risk.set_engine_ledger(name, f(spec, "seed_usd")?);
    Ok(Ctx::bare(SpotWallet::new(wallet, f(spec, "spot_fee")?, f(spec, "latency_mean_bps")?, f(spec, "latency_jitter_bps")?), risk))
}

pub(crate) fn dir_str(d: Side) -> &'static str { if d == Side::Long { "long" } else { "short" } }

pub fn wallet(v: &Value) -> Res<(PerpWallet, String)> {
    let w = PerpWallet::new(f(&v["wallet"], "USDT")?, rules(&v["perp"])?, f(v, "latency_mean_bps")?, f(v, "latency_jitter_bps")?);
    let by = v["perps"].as_object().map_or(Ok(Default::default()), |o| o.iter().map(|(k, r)| Ok((k.clone(), rules(r)?))).collect::<Res<_>>())?;
    Ok((w.with_symbols(by), s(v, "wallet_key")?))
}

fn rules(r: &Value) -> Res<PerpRules> {
    let tiers = r["tiers"].as_array().ok_or("spec has no perp.tiers")?.iter().map(|t| Ok([0, 1, 2, 3].map(|i| t[i].as_f64()).into_iter().collect::<Option<Vec<_>>>().ok_or("perp.tiers shape")?.try_into().unwrap())).collect::<Res<Vec<[f64; 4]>>>()?;
    Ok(PerpRules { qty_step: f(r, "qty_step")?, qty_digits: r["qty_digits"].as_i64().map(|d| d as i32), min_cost: f(r, "min_cost")?, min_base: f(r, "min_base")?, fee: f(r, "fee")?, tiers, tier_by_qty: r["tier_by_qty"].as_bool().ok_or("perp.tier_by_qty")?, liq_fee: r["liq_fee"].as_f64() })
}

/// What the forced-liquidation alert adds about the private strategies (M107.2).
#[cfg(private)]
use private::LIQ_NOTE;
#[cfg(not(private))]
const LIQ_NOTE: &str = "";
/// The live check every minute: looks for a cross liquidation at the present values of what is held (told if there was one) and gives the margin state (shape of the Python margin_status). With any value missing no liquidation is judged.
pub(crate) fn margin_status(cx: &mut Ctx, name: &str, held: &[(String, Inst)]) -> Res<Value> {
    let marks: std::collections::HashMap<String, f64> = held.iter().map(|(_, i)| (i.symbol.clone(), last_px(cx, i))).collect();
    let us = cx.clock.us();
    let w = cx.perp(name)?;
    let gone = w.check_liquidation(&marks, us);
    if !gone.is_empty() { cx.save_all(name, &[], None)? }                            // the fact of the liquidation is kept even if clearing up the position comes late
    let w = cx.perp(name)?;
    let v = w.status(&marks).map_or_else(|| json!({"ok": false, "reason": "mark price unavailable", "positions": [], "liquidated": []}), |s| json!({
        "ok": true, "equity": s.equity, "maint": s.maint, "notional": s.notional, "effective_leverage": if s.equity > 0.0 { s.notional / s.equity } else { 0.0 }, "liquidated": gone,
        "positions": s.positions.iter().filter_map(|(k, d)| w.pos(k).map(|p| json!({"position_id": k, "symbol": p.symbol, "side": dir_str(p.side), "liq_distance_pct": (d * 10.0).round() / 10.0, "notional": p.qty * marks[&p.symbol]}))).collect::<Vec<_>>()}));
    if !gone.is_empty() {
        let syms: Vec<&str> = held.iter().filter(|(k, _)| gone.contains(k)).map(|(_, i)| i.symbol.as_str()).collect();
        eprintln!("{name}: cross liquidation {gone:?} — settled at once");
        cx.tell(format!("{} liquidated ({}) — settled at once{LIQ_NOTE}", gone.len(), syms.join(", ")))
    }
    Ok(v)
}
