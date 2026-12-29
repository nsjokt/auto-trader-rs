//! 위험 L0·L2 + 자본·엔진 장부 — Python core/risk_manager.RiskManager(allow_trade·register_open·record_close·engine_capital).
//! L1·L3·L4·L5·섹터 한도는 12-19 사용자 결정으로 Python 에서도 삭제됨.
use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
pub struct RiskLimits { pub max_orders_per_minute: usize, pub max_notional_per_coin_usd: f64, pub max_positions_per_strategy: usize }

#[derive(Debug, Clone, PartialEq)]
pub enum Decision { Allow, Block(String) }

/// 원장 open_positions 한 줄.
#[derive(Debug, Clone)]
pub struct RestoredOpen { pub pid: String, pub engine: String, pub symbol: String, pub size_usd: f64, pub opened_at: String, pub state: Option<String> }

struct Open { engine: String, symbol: String, size_usd: f64 }

pub struct Risk {
    initial: f64,
    current: f64,
    limits: RiskLimits,
    state: String,
    recent: Vec<f64>,
    open: Vec<(String, Open)>,                 // 등록 순서(Python dict) — 코인별 합계를 같은 순서로 더한다
    ledger: HashMap<String, (f64, f64)>,       // 엔진 → (시드, 실현 손익)
}

pub fn coin_of(symbol: &str) -> String { symbol.replace("USDT", "").replace("KRW-", "") }

/// 계좌 한도(L0).
#[derive(Clone, Copy, Debug)]
pub struct L0 { pub max_orders_per_minute: usize, pub max_notional_per_coin_usd: f64 }

/// L0 판정(엔진 안 위험 관리와 공유 한도 서버가 같이 쓴다): 막는 코드 또는 None(통과 = 주문 시각을 센다). used = 그 코인에 이미 쓴 금액.
pub fn check_l0(state: &str, recent: &mut Vec<f64>, lim: &L0, used: f64, size_usd: f64, now: f64) -> Option<&'static str> {
    if state == "HALTED" { return Some("TRADING_HALTED") }
    if state == "REDUCING" { return Some("TRADING_REDUCING") }
    recent.retain(|&t| t > now - 60.0);
    if recent.len() >= lim.max_orders_per_minute { return Some("RATE_LIMIT_EXCEEDED") }
    if size_usd <= 0.0 || (used + size_usd).is_nan() { return Some("SIZE_INVALID") }      // NaN 은 아래 비교를 모두 지나간다
    if used + size_usd > lim.max_notional_per_coin_usd { return Some("COIN_NOTIONAL_EXCEEDED") }
    recent.push(now);
    None
}

impl Risk {
    pub fn new(initial_capital: f64, limits: RiskLimits) -> Self {
        Risk { initial: initial_capital, current: initial_capital, limits, state: "ACTIVE".into(), recent: vec![], open: vec![], ledger: HashMap::new() }
    }
    /// 라이브: 전체 실현 손익(원장, 모든 프로세스)로 전체 자본을 맞춘다.
    pub fn sync_total(&mut self, total_pnl: f64) { self.current = self.initial + total_pnl }
    pub fn strategy_full(&self, engine: &str) -> bool { self.open.iter().filter(|(_, p)| p.engine == engine).count() >= self.limits.max_positions_per_strategy }
    pub fn current_capital(&self) -> f64 { self.current }
    pub fn set_trading_state(&mut self, s: &str) { if matches!(s, "ACTIVE" | "REDUCING" | "HALTED") { self.state = s.into() } }
    pub fn set_engine_ledger(&mut self, engine: &str, seed: f64) { self.ledger.insert(engine.into(), (seed, 0.0)); }

    /// 재시작 복원(_restore_capital_state·set_engine_ledger(since)·_load_open_positions): 전체 자본 = 시작 자본 + 실현 손익 합.
    pub fn restore(&mut self, engine: &str, total_pnl: f64, engine_pnl: f64, open: &[RestoredOpen]) {
        self.sync_total(total_pnl);                                          // 엔진 여럿이 차례로 복원해도 한 번만 센다
        if let Some(l) = self.ledger.get_mut(engine) { l.1 = engine_pnl }
        for o in open { self.register_open(&o.pid, &o.engine, &o.symbol, o.size_usd); }
    }

    /// 엔진 자본: 장부가 있으면 max(0, 시드 + 손익), 없으면 전체 자본.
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

    /// 포지션 아닌 운영 손익(재조정). credit = 엔진 장부(사이징 기준)에도 더한다. 반환 = 뒤 전체 자본.
    pub fn adjust(&mut self, engine: &str, pnl: f64, credit: bool) -> f64 {
        self.current += pnl;
        if let Some(l) = self.ledger.get_mut(engine).filter(|_| credit) { l.1 += pnl }
        self.current
    }

    /// 청산: 전체 자본 += 손익, 엔진 장부 손익 += 손익. 반환 = 청산 뒤 전체 자본(원장 capital_after).
    pub fn record_close(&mut self, pid: &str, pnl: f64) -> Option<f64> {
        let i = self.open.iter().position(|(k, _)| k == pid)?;
        let (_, p) = self.open.remove(i);
        self.current += pnl;
        if let Some(l) = self.ledger.get_mut(&p.engine) { l.1 += pnl }
        Some(self.current)
    }
}
