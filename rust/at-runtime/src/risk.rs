//! Risk L0 and L2 + capital and engine books — as the Python core/risk_manager.RiskManager (allow_trade, register_open, record_close, engine_capital).
//! L1, L3, L4, L5 and the sector limit were removed by user decision of 12-19 (in Python too).
use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
pub struct RiskLimits { pub max_orders_per_minute: usize, pub max_notional_per_coin_usd: f64, pub max_positions_per_strategy: usize }

#[derive(Debug, Clone, PartialEq)]
pub enum Decision { Allow, Block(String) }

/// One row of the ledger's open_positions.
#[derive(Debug, Clone)]
pub struct RestoredOpen { pub pid: String, pub engine: String, pub symbol: String, pub size_usd: f64, pub opened_at: String, pub state: Option<String> }

struct Open { engine: String, symbol: String, size_usd: f64 }

pub struct Risk {
    initial: f64,
    current: f64,
    limits: RiskLimits,
    state: String,
    recent: Vec<f64>,
    open: Vec<(String, Open)>,                 // in the order of registration (a Python dict) — so that sums per coin add up in the same order
    ledger: HashMap<String, (f64, f64)>,       // engine → (seed, realised P&L)
}

pub fn coin_of(symbol: &str) -> String { symbol.replace("USDT", "").replace("KRW-", "") }

/// Limits of the account (L0).
#[derive(Clone, Copy, Debug)]
pub struct L0 { pub max_orders_per_minute: usize, pub max_notional_per_coin_usd: f64 }

/// The L0 decision (shared by the risk manager inside the engine and the shared limits): the blocking code, or None (passed = the order time is counted). used = amount already in that coin.
pub fn check_l0(state: &str, recent: &mut Vec<f64>, lim: &L0, used: f64, size_usd: f64, now: f64) -> Option<&'static str> {
    if state == "HALTED" { return Some("TRADING_HALTED") }
    if state == "REDUCING" { return Some("TRADING_REDUCING") }
    recent.retain(|&t| t > now - 60.0);
    if recent.len() >= lim.max_orders_per_minute { return Some("RATE_LIMIT_EXCEEDED") }
    if size_usd <= 0.0 || (used + size_usd).is_nan() { return Some("SIZE_INVALID") }      // NaN would pass all the comparisons below
    if used + size_usd > lim.max_notional_per_coin_usd { return Some("COIN_NOTIONAL_EXCEEDED") }
    recent.push(now);
    None
}

impl Risk {
    pub fn new(initial_capital: f64, limits: RiskLimits) -> Self {
        Risk { initial: initial_capital, current: initial_capital, limits, state: "ACTIVE".into(), recent: vec![], open: vec![], ledger: HashMap::new() }
    }
    /// Live: brings the total capital in line with all realised P&L (ledger, all processes).
    pub fn sync_total(&mut self, total_pnl: f64) { self.current = self.initial + total_pnl }
    pub fn strategy_full(&self, engine: &str) -> bool { self.open.iter().filter(|(_, p)| p.engine == engine).count() >= self.limits.max_positions_per_strategy }
    pub fn current_capital(&self) -> f64 { self.current }
    pub fn set_trading_state(&mut self, s: &str) { if matches!(s, "ACTIVE" | "REDUCING" | "HALTED") { self.state = s.into() } }
    pub fn set_engine_ledger(&mut self, engine: &str, seed: f64) { self.ledger.insert(engine.into(), (seed, 0.0)); }

    /// Restoring after a restart (_restore_capital_state, set_engine_ledger(since), _load_open_positions): total capital = starting capital + sum of realised P&L.
    pub fn restore(&mut self, engine: &str, total_pnl: f64, engine_pnl: f64, open: &[RestoredOpen]) {
        self.sync_total(total_pnl);                                          // counted once even when several engines restore one after the other
        if let Some(l) = self.ledger.get_mut(engine) { l.1 = engine_pnl }
        for o in open { self.register_open(&o.pid, &o.engine, &o.symbol, o.size_usd); }
    }

    /// Capital of an engine: max(0, seed + P&L) when it has a book, else the total capital.
    pub fn engine_capital(&self, engine: &str) -> f64 {
        match self.ledger.get(engine) { Some((s, p)) => (s + p).max(0.0), None => self.current }
    }

    pub fn allow_trade(&mut self, engine: &str, coin: &str, size_usd: f64, now: f64) -> Decision {
        let used: f64 = self.open.iter().filter(|(_, p)| coin_of(&p.symbol) == coin).map(|(_, p)| p.size_usd).sum();
        let lim = L0 { max_orders_per_minute: self.limits.max_orders_per_minute, max_notional_per_coin_usd: self.limits.max_notional_per_coin_usd };
        if let Some(c) = check_l0(&self.state, &mut self.recent, &lim, used, size_usd, now) { return Decision::Block(c.into()) }
        if self.strategy_full(engine) {
            return Decision::Block("STRATEGY_POSITIONS_EXCEEDED".into())
        }
        Decision::Allow
    }

    pub fn register_open(&mut self, pid: &str, engine: &str, symbol: &str, size_usd: f64) {
        self.open.retain(|(k, _)| k != pid);   // INSERT OR REPLACE
        self.open.push((pid.into(), Open { engine: engine.into(), symbol: symbol.into(), size_usd }));
    }

    /// P&L that is not from a position (rebalancing). credit = also added to the engine's book (the base for sizing). Returns the total capital after it.
    pub fn adjust(&mut self, engine: &str, pnl: f64, credit: bool) -> f64 {
        self.current += pnl;
        if let Some(l) = self.ledger.get_mut(engine).filter(|_| credit) { l.1 += pnl }
        self.current
    }

    /// A close: total capital += P&L, P&L of the engine's book += P&L. Returns the total capital after the close (capital_after in the ledger).
    pub fn record_close(&mut self, pid: &str, pnl: f64) -> Option<f64> {
        let i = self.open.iter().position(|(k, _)| k == pid)?;
        let (_, p) = self.open.remove(i);
        self.current += pnl;
        if let Some(l) = self.ledger.get_mut(&p.engine) { l.1 += pnl }
        Some(self.current)
    }
}
