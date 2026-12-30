//! paper 현물 지갑 — Python exchanges/paper.PaperSpotExchange.market_buy·market_sell(운영 조립 슬리피지 = at-core paper_fill).
use at_core::fill::{mid, paper_fill, Level, Side};
use crate::replay::{iso_naive, parse_iso, Res};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct SpotFill { pub avg_price: f64, pub filled: f64, pub fee: f64 }

#[derive(Debug, Clone, PartialEq)]
pub enum OrderError { NoLiquidity, Insufficient(String), CannotFill, Refused }

/// 이체 중인 코인(Python _pending_transfers 한 칸). out = 내보낸 기록(확인만), 아니면 들어올 입금.
#[derive(Debug, Clone, PartialEq)]
pub struct Transfer { pub coin: String, pub amount: f64, pub ready_us: i64, pub to: String, pub out: bool }

pub struct SpotWallet { bal: BTreeMap<String, f64>, moving: BTreeMap<String, Transfer>, spot_fee: f64, mean_bps: f64, jitter_bps: f64 }

/// _extract_base·_extract_quote.
pub fn split_symbol(sym: &str) -> (String, String) {
    if let Some(b) = sym.strip_prefix("KRW-") { return (b.split('-').next().unwrap_or(b).to_string(), "KRW".into()) }
    if sym.ends_with("USDT") { return (sym.replace("USDT", ""), "USDT".into()) }
    (sym.to_string(), "USDT".into())
}

/// 쓸 수 있는 수량: 충분하면 요청 그대로, 실수 오차(10억분의 1)만큼 모자라면 가진 만큼, 정말 모자라면 None(Python _spendable).
fn spendable(have: f64, amount: f64) -> Option<f64> {
    if have >= amount { return Some(amount) }
    let near = amount * (1.0 - 1e-9);
    (have >= near && near > 0.0).then_some(have)
}

impl SpotWallet {
    pub fn new(balances: BTreeMap<String, f64>, spot_fee: f64, mean_bps: f64, jitter_bps: f64) -> Self {
        SpotWallet { bal: balances, moving: BTreeMap::new(), spot_fee, mean_bps, jitter_bps }
    }
    pub fn balances(&self) -> &BTreeMap<String, f64> { &self.bal }
    pub fn fee_rate(&self) -> f64 { self.spot_fee }

    /// paper_state 모양(Python PaperSpotExchange._save_state).
    pub fn to_json(&self) -> Value {
        let moving: Map<String, Value> = self.moving.iter().map(|(k, t)| {
            let mut v = json!({"coin": t.coin, "amount": t.amount, "ready_at": iso_naive(t.ready_us), "to_address": t.to});
            if t.out { v["outgoing"] = true.into() }
            (k.clone(), v)
        }).collect();
        json!({"balances": self.bal, "pending_transfers": moving})
    }
    /// 저장된 상태로 바꾼다. 모양이 이상하면 오류 — 반쯤 읽은 지갑으로 돌지 않는다.
    pub fn load(&mut self, v: &Value) -> Res<()> {
        let num = |x: &Value, k: &str| x.as_f64().ok_or_else(|| format!("spot wallet {k}: not a number"));
        let txt = |x: &Value, k: &str| x[k].as_str().map(String::from).ok_or_else(|| format!("spot wallet transfer has no {k}"));
        let bal = v["balances"].as_object().ok_or("spot wallet has no balances")?.iter().map(|(k, x)| Ok((k.clone(), num(x, k)?))).collect::<Res<_>>()?;
        let none = Map::new();
        let moving = match &v["pending_transfers"] { Value::Null => &none, x => x.as_object().ok_or("spot wallet pending_transfers: odd shape")? }.iter().map(|(k, x)| Ok((k.clone(), Transfer {
            coin: txt(x, "coin")?, amount: num(&x["amount"], "transfer amount")?, ready_us: parse_iso(&txt(x, "ready_at")?)?, to: txt(x, "to_address")?, out: x["outgoing"] == true }))).collect::<Res<_>>()?;
        (self.bal, self.moving) = (bal, moving);
        Ok(())
    }

    /// 출금: 잔고에서 빼고 확인 대기로. false = 잔고 부족.
    pub fn withdraw(&mut self, tx: &str, coin: &str, amount: f64, to: &str, ready_us: i64) -> bool {
        let Some(b) = self.bal.get_mut(coin) else { return false };
        let Some(amount) = spendable(*b, amount) else { return false };
        *b -= amount;
        self.moving.insert(tx.into(), Transfer { coin: coin.into(), amount, ready_us, to: to.into(), out: true });
        true
    }
    /// 받는 쪽: 보낸 쪽 확인이 끝난 입금을 등록한다(확인하면 잔고에 들어온다).
    pub fn incoming(&mut self, tx: &str, coin: &str, amount: f64, now_us: i64) {
        self.moving.insert(tx.into(), Transfer { coin: coin.into(), amount, ready_us: now_us, to: "(simulated_binance_deposit)".into(), out: false });
    }
    /// 이체 확인. 됐으면 기록을 지우고(입금이면 잔고에 더함) 돌려준다. 모르는 번호·아직이면 None.
    pub fn check_transfer(&mut self, tx: &str, now_us: i64) -> Option<Transfer> {
        if self.moving.get(tx)?.ready_us > now_us { return None }
        let t = self.moving.remove(tx)?;
        if !t.out { *self.bal.entry(t.coin.clone()).or_insert(0.0) += t.amount }
        Some(t)
    }
    /// 같은 거래소 안 이체용 출금 — 있는 만큼만, 옮긴 금액을 돌려준다.
    pub fn transfer_out(&mut self, asset: &str, amount: f64) -> f64 {
        let moved = self.balance(asset).min(amount).max(0.0);
        if moved > 0.0 { *self.bal.entry(asset.into()).or_insert(0.0) -= moved }
        moved
    }
    /// 같은 거래소 안 이체 입금(선물 → 현물).
    pub fn transfer_in(&mut self, asset: &str, amount: f64) { *self.bal.entry(asset.into()).or_insert(0.0) += amount }
    pub fn balance(&self, asset: &str) -> f64 { self.bal.get(asset).copied().unwrap_or(0.0) }

    /// 금액(quote)만큼 매수. ts_us = 호가 시각(리플레이 SimClock.utcnow, naive UTC 마이크로초).
    pub fn market_buy(&mut self, sym: &str, quote: f64, bids: &[Level], asks: &[Level], ts_us: i64) -> Result<SpotFill, OrderError> {
        if asks.is_empty() { return Err(OrderError::NoLiquidity) }
        let (base, qa) = split_symbol(sym);
        if self.balance(&qa) < quote { return Err(OrderError::Insufficient(qa)) }
        let f = paper_fill(sym, bids, asks, ts_us, Side::Buy, quote, self.mean_bps, self.jitter_bps);
        if f.avg_price == 0.0 { return Err(OrderError::CannotFill) }
        let fee = f.filled_quote * self.spot_fee;
        self.bal.insert(qa.clone(), self.balance(&qa) - f.filled_quote - fee);
        self.bal.insert(base.clone(), self.balance(&base) + f.filled_base);
        Ok(SpotFill { avg_price: f.avg_price, filled: f.filled_base, fee })
    }

    /// 수량(base)만큼 매도. 목표 금액 = 수량 × 호가 중간값(파는 호가가 비었으면 가장 비싼 사는 호가 — 0 이면 살 사람이 있어도 못 판다).
    pub fn market_sell(&mut self, sym: &str, base_amount: f64, bids: &[Level], asks: &[Level], ts_us: i64) -> Result<SpotFill, OrderError> {
        if bids.is_empty() { return Err(OrderError::NoLiquidity) }
        let (base, qa) = split_symbol(sym);
        let Some(base_amount) = spendable(self.balance(&base), base_amount) else { return Err(OrderError::Insufficient(base)) };
        let m = if asks.is_empty() { bids[0].price } else { mid(bids, asks) };
        let f = paper_fill(sym, bids, asks, ts_us, Side::Sell, base_amount * m, self.mean_bps, self.jitter_bps);
        if f.avg_price == 0.0 { return Err(OrderError::CannotFill) }
        let gross = base_amount * f.avg_price;
        let fee = gross * self.spot_fee;
        // Python: balances[base] -= 수량 — 자산 키가 없으면 KeyError(수량 0 매도가 체결될 때). 같은 자리에서 멈춘다.
        let b = self.bal.get_mut(&base).ok_or(OrderError::Insufficient(base.clone()))?;
        *b -= base_amount;
        self.bal.insert(qa.clone(), self.balance(&qa) + (gross - fee));
        Ok(SpotFill { avg_price: f.avg_price, filled: base_amount, fee })
    }
}
