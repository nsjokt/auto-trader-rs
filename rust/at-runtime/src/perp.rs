//! 무기한 선물 paper 지갑 — Python exchanges/paper.PaperFuturesExchange(운영 조립: 3층 슬리피지·수량 단위·최소 금액·펀딩·교차 청산)의 롱·숏.
//! 상태 JSON(paper_state) 모양도 같다 — 어느 쪽이 이어받아도 읽힌다. 배율 = 1 고정, only the short of a wallet made with hedge() up to 2 (hedge strategies, user approval 11-19).
use crate::replay::{parse_iso, Res};
use at_core::fill::{mid, paper_fill, py_naive_str, Level, Side as Order};
use at_core::guard::Side;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};

const DEFAULT_MMR: f64 = 0.005;
pub const HEDGE_SHORT_MAX_LEVERAGE: u8 = 2;         // exchanges/base.py — 올리는 것은 사용자 결정

/// 종목·거래소 규칙(명세가 준다). min_notional = min_cost(금액) 이 있으면 그 값, 없으면 min_base(최소 수량, 코인) × 현재가.
#[derive(Clone, Debug, Default)]
pub struct PerpRules { pub qty_step: f64, pub qty_digits: Option<i32>, pub min_cost: f64, pub min_base: f64, pub fee: f64, pub tiers: Vec<[f64; 4]>, pub tier_by_qty: bool, pub liq_fee: Option<f64> }

#[derive(Clone, Debug, PartialEq)]
pub struct PerpFill { pub price: f64, pub qty: f64, pub fee: f64, pub waived: f64, pub until_us: i64 }      // until_us = 들고 있던 마지막 때(강제 청산이면 그때) — 원장의 펀딩도 여기까지 센다 · waived = 강제 청산에서 지갑이 떠안지 않은 손실(0 에서 멈춘 몫) — 원장 손익에 더하면 지갑과 같아진다

#[derive(Clone, Debug, PartialEq)]
pub enum PerpError { Leverage, Insufficient, MinNotional, ZeroQty, BadPrice, NotFound, Refused }

#[derive(Clone, Debug)]
pub struct PerpPos { pub symbol: String, pub side: Side, pub entry: f64, pub qty: f64, pub margin: f64, pub fee: f64, pub opened_us: i64, pub lev: u8 }

#[derive(Clone, Debug)]
struct Liquidated { symbol: String, price: f64, fee: f64, qty: f64, side: Side, entry: f64, opened_us: i64, gone_us: Option<i64>, waived: f64 }

#[derive(Clone, Debug)]
pub struct PerpStatus { pub equity: f64, pub maint: f64, pub notional: f64, pub positions: Vec<(String, f64)> }      // (pid, 청산까지 거리 %)

pub struct PerpWallet { bal: BTreeMap<String, f64>, pos: Vec<(String, PerpPos)>, gone: Vec<(String, Liquidated)>, rules: PerpRules, by_symbol: HashMap<String, PerpRules>, mean_bps: f64, jitter_bps: f64, max_lev: u8 }

impl PerpRules {
    /// 수량 내림. qty_digits = 바이낸스(RealBinance._round_qty: 소수 자릿수로 내림, 0 이 되면 0 = 주문 거부), 아니면 ccxt 단위 내림(한 단위도 안 되면 0 = 주문 거부 — 거래소가 못 받는 수량으로 체결하지 않는다).
    pub fn round(&self, q: f64) -> f64 {
        match self.qty_digits { Some(d) => { let k = 10f64.powi(d); (q * k + 1e-9).floor() / k } None if q < self.qty_step => 0.0, None => round_down(q, self.qty_step) }
    }
}

/// ccxt amount_to_precision(TRUNCATE, TICK_SIZE): 십진 문자열로 내림(0.3 을 0.1 단위로 = 0.3). 내림이 0 이면 ccxt 가 거부하고 Python 은 원래 수량을 쓴다.
pub fn round_down(q: f64, step: f64) -> f64 {
    if step <= 0.0 || !q.is_finite() || q <= 0.0 { return q }
    let dec = |x: f64| { let s = format!("{x}"); let (a, b) = s.split_once('.').unwrap_or((&s, "")); (format!("{a}{b}"), b.len()) };
    let ((a, da), (b, db)) = (dec(q), dec(step));
    let d = da.max(db);
    let up = |s: String, k: usize| -> Option<i128> { s.parse::<i128>().ok()?.checked_mul(10i128.checked_pow((d - k) as u32)?) };
    let (Some(n), Some(m)) = (up(a, da), up(b, db)) else { return (q / step).floor() * step };      // 38자리를 넘는 값(현실에 없음)
    let r = n / m * m;
    if r == 0 { return q }
    let s = format!("{r:0>width$}", width = d + 1);
    format!("{}.{}", &s[..s.len() - d], &s[s.len() - d..]).trim_end_matches('.').parse().unwrap_or(q)
}

/// 보유 중 펀딩 = 금액 × Σ정산율(start < 정산 시각 ≤ end). 숏은 그대로, 롱은 부호 반전(exchanges/base.funding_sum).
pub fn funding_sum(events: &[(i64, f64)], notional: f64, side: Side, start_ms: i64, end_ms: i64) -> f64 {
    let t: f64 = events.iter().filter(|(t, _)| start_ms < *t && *t <= end_ms).map(|(_, r)| notional * r).sum();
    if side == Side::Long { -t } else { t }
}

type Book<'a> = (&'a [Level], &'a [Level]);

impl PerpWallet {
    pub fn new(usdt: f64, rules: PerpRules, mean_bps: f64, jitter_bps: f64) -> Self {
        PerpWallet { bal: [("USDT".to_string(), usdt)].into(), pos: vec![], gone: vec![], rules, by_symbol: HashMap::new(), mean_bps, jitter_bps, max_lev: 1 }
    }
    /// Hedge short wallet — the short only, up to HEDGE_SHORT_MAX_LEVERAGE. 다른 엔진의 지갑은 1배가 아니면 진입도 읽기도 거부한다.
    pub fn hedge(mut self) -> Self { self.max_lev = HEDGE_SHORT_MAX_LEVERAGE; self }
    fn lev_ok(&self, side: Side, lev: u8) -> bool { lev == 1 || (side == Side::Short && (1..=self.max_lev).contains(&lev)) }
    /// 종목마다 수량 단위·최소 금액·유지증거금이 다른 지갑(여러 코인 엔진). 수수료·강제 청산 비용은 거래소 공통이라 기본 규칙을 쓴다.
    pub fn with_symbols(mut self, by: HashMap<String, PerpRules>) -> Self { self.by_symbol = by; self }
    fn of(&self, sym: &str) -> &PerpRules { self.by_symbol.get(sym).unwrap_or(&self.rules) }
    pub fn usdt(&self) -> f64 { self.bal.get("USDT").copied().unwrap_or(0.0) }
    fn add(&mut self, x: f64) { *self.bal.entry("USDT".into()).or_insert(0.0) += x }
    pub fn pos(&self, pid: &str) -> Option<&PerpPos> { self.pos.iter().find(|(k, _)| k == pid).map(|(_, p)| p) }
    pub fn ids(&self) -> Vec<String> { self.pos.iter().map(|(k, _)| k.clone()).collect() }
    pub fn liquidated_ids(&self) -> Vec<String> { self.gone.iter().map(|(k, _)| k.clone()).collect() }

    fn min_notional(&self, sym: &str, last: f64) -> f64 { let r = self.of(sym); if r.min_cost > 0.0 { r.min_cost } else { r.min_base * last } }

    /// 거래소가 안 받을 만큼 작은 금액인가(무기한이 없는 종목은 최소 금액이 끝없이 크다).
    pub fn too_small(&self, sym: &str, quote: f64, last: f64) -> bool { quote < self.min_notional(sym, last) }

    /// 1배 진입(금액). last = 현재가(호가 한쪽이 비었을 때 체결가로 쓴다). ts_us = 호가·진입 시각.
    pub fn open(&mut self, pid: &str, sym: &str, side: Side, quote: f64, book: Book, last: f64, ts_us: i64) -> Result<PerpFill, PerpError> {
        self.open_lev(pid, sym, side, quote, 1, book, last, ts_us)
    }
    /// 배율 진입: 증거금 = 금액 ÷ 배율 + 수수료. 배율이 허용 밖이면 거부.
    #[allow(clippy::too_many_arguments)]
    pub fn open_lev(&mut self, pid: &str, sym: &str, side: Side, quote: f64, lev: u8, (bids, asks): Book, last: f64, ts_us: i64) -> Result<PerpFill, PerpError> {
        if !self.lev_ok(side, lev) { return Err(PerpError::Leverage) }
        if self.usdt() < quote / lev as f64 { return Err(PerpError::Insufficient) }
        if self.too_small(sym, quote, last) { return Err(PerpError::MinNotional) }
        let o = if side == Side::Long { Order::Buy } else { Order::Sell };
        let mut got = None;
        if !(if o == Order::Buy { asks } else { bids }).is_empty() {
            let f = paper_fill(sym, bids, asks, ts_us, o, quote, self.mean_bps, self.jitter_bps);
            if f.avg_price > 0.0 && f.filled_base > 0.0 { got = Some((f.avg_price, f.filled_base)) }
        }
        let (price, raw) = got.unwrap_or((last, if last > 0.0 { quote / last } else { 0.0 }));
        let qty = self.of(sym).round(raw);
        if price <= 0.0 { return Err(PerpError::BadPrice) }
        if qty <= 0.0 { return Err(PerpError::ZeroQty) }
        if self.too_small(sym, qty * price, if last > 0.0 { last } else { price }) { return Err(PerpError::MinNotional) }      // 주문 단위로 내린 뒤에도 최소 금액. 현재가를 모르면 체결가로
        let fee = qty * price * self.rules.fee;
        let margin = qty * price / lev as f64 + fee;                                       // 산 만큼만 잠근다(내린 나머지는 쓸 수 있는 돈)
        self.add(-margin);
        self.pos.push((pid.into(), PerpPos { symbol: sym.into(), side, entry: price, qty, margin, fee, opened_us: ts_us, lev }));
        Ok(PerpFill { price, qty, fee, waived: 0.0, until_us: ts_us })
    }

    /// 그 포지션을 연 때(강제 청산된 것도).
    pub fn opened(&self, pid: &str) -> Option<i64> { self.pos(pid).map(|p| p.opened_us).or_else(|| self.gone.iter().find(|x| x.0 == pid && x.1.opened_us > 0).map(|x| x.1.opened_us)) }      // 0 = 연 때를 안 적던 옛 기록

    /// 전량 청산. 이미 교차 청산된 포지션이면 그 체결을 한 번 돌려준다: 가격 손익은 청산 때 반영됐고, 여기서는 들고 있는 동안의 펀딩만 넣는다(12-27 사용자 결정 7).
    /// 손실은 지갑에 있던 돈까지다 — 못 떠안은 몫(waived)이 있으면 받은 펀딩은 그것부터 메운다. shortcut: 몫은 포지션 금액 비율로 나눈다, 보유가 둘이고 펀딩이 한쪽에 몰리면 센트 단위로 다르다.
    pub fn close(&mut self, pid: &str, (bids, asks): Book, last: f64, funding: &[(i64, f64)], ts_us: i64) -> Result<PerpFill, PerpError> {
        if let Some(i) = self.gone.iter().position(|(k, _)| k == pid) {
            let g = self.gone.remove(i).1;
            let until_us = g.gone_us.map_or(ts_us, |t| t.min(ts_us));                   // 정리가 늦어도 없는 포지션의 정산은 안 받는다
            let fund = funding_sum(funding, g.entry * g.qty, g.side, g.opened_us.div_euclid(1000), until_us.div_euclid(1000));
            let paid = if g.waived > 0.0 { (fund - g.waived).max(0.0) } else { fund.max(-self.usdt().max(0.0)) };
            self.add(paid);
            return Ok(PerpFill { price: g.price, qty: g.qty, fee: g.fee, waived: g.waived + paid - fund, until_us });
        }
        let i = self.pos.iter().position(|(k, _)| k == pid).ok_or(PerpError::NotFound)?;
        let p = self.pos[i].1.clone();
        let o = if p.side == Side::Long { Order::Sell } else { Order::Buy };
        let mut price = 0.0;
        if let Some(top) = (if o == Order::Buy { asks } else { bids }).first() {
            let m = if bids.is_empty() || asks.is_empty() { top.price } else { mid(bids, asks) };      // 반대쪽이 비어도 이쪽 호가로 닫는다(현물 market_sell 과 같음)
            price = paper_fill(&p.symbol, bids, asks, ts_us, o, p.qty * m, self.mean_bps, self.jitter_bps).avg_price;
        }
        if price <= 0.0 { price = last }
        if price <= 0.0 { return Err(PerpError::BadPrice) }
        let gross = if p.side == Side::Long { (price - p.entry) * p.qty } else { (p.entry - price) * p.qty };
        let fee = price * p.qty * self.rules.fee;
        let fund = funding_sum(funding, p.entry * p.qty, p.side, p.opened_us.div_euclid(1000), ts_us.div_euclid(1000));
        self.add(p.margin - p.fee + (gross - fee + fund));
        self.pos.remove(i);
        Ok(PerpFill { price, qty: p.qty, fee, waived: 0.0, until_us: ts_us })
    }

    fn maint(&self, sym: &str, qty: f64, px: f64) -> f64 {
        let (n, rules) = ((qty * px).abs(), self.of(sym));
        let key = if rules.tier_by_qty { qty.abs() } else { n };
        match rules.tiers.iter().find(|t| key <= t[1]).or(rules.tiers.last()) { Some(t) => (n * t[2] - t[3]).max(0.0), None => n * DEFAULT_MMR }
    }

    /// (자기자본, 유지증거금, 금액 합). 표시가가 하나라도 없으면 None — 청산 판단을 하지 않는다.
    fn equity(&self, marks: &HashMap<String, f64>) -> Option<(f64, f64, f64)> {
        let (mut eq, mut maint, mut notional) = (self.usdt(), 0.0, 0.0);
        for (_, p) in &self.pos {
            let px = marks.get(&p.symbol).copied().filter(|x| *x > 0.0)?;
            eq += p.margin - p.fee;
            eq += if p.side == Side::Long { (px - p.entry) * p.qty } else { (p.entry - px) * p.qty };
            maint += self.maint(&p.symbol, p.qty, px);
            notional += (p.qty * px).abs();
        }
        Some((eq, maint, notional))
    }

    pub fn status(&self, marks: &HashMap<String, f64>) -> Option<PerpStatus> {
        let (equity, maint, notional) = self.equity(marks)?;
        let mut positions: Vec<(String, f64)> = self.pos.iter().map(|(k, p)| {
            let px = marks[&p.symbol];
            let n = p.qty * px;
            let mmr = self.maint(&p.symbol, p.qty, px) / n;
            (k.clone(), (equity - maint) / (n * if p.side == Side::Long { 1.0 - mmr } else { 1.0 + mmr }) * 100.0)
        }).collect();
        positions.sort_by(|a, b| a.1.total_cmp(&b.1));
        Some(PerpStatus { equity, maint, notional, positions })
    }

    /// 자기자본 ≤ 유지증거금이면 전 포지션 강제 청산. 표시가를 모르면 하지 않는다(부르는 엔진이 같은 marks 로 status 를 내 '모름'을 알린다). 반환 = 청산된 pid(다음 close 가 그 체결을 받는다).
    pub fn check_liquidation(&mut self, marks: &HashMap<String, f64>, ts_us: i64) -> Vec<String> {
        if self.pos.is_empty() { return vec![] }
        let Some((eq, maint, notional)) = self.equity(marks) else { return vec![] };
        if eq > maint { return vec![] }
        let left = eq.max(0.0);
        let cost = self.rules.liq_fee.map_or(left, |r| notional * r).min(left);
        let out = self.ids();
        for (k, p) in std::mem::take(&mut self.pos) {
            let px = marks[&p.symbol];
            let part = |x: f64| if notional > 0.0 { x * (p.qty * px).abs() / notional } else { 0.0 };
            let (fee, waived) = (part(cost), part((-eq).max(0.0)));
            self.gone.push((k, Liquidated { symbol: p.symbol, price: px, fee, qty: p.qty, side: p.side, entry: p.entry, opened_us: p.opened_us, gone_us: Some(ts_us), waived }));
        }
        self.bal.insert("USDT".into(), (eq - cost).max(0.0));
        out
    }

    /// 내부 이체(paper): + = 입금, − = 출금.
    pub fn transfer(&mut self, usd: f64) { self.add(usd) }

    /// 묶인 증거금 합(진입 수수료 포함 — Python margin_used).
    pub fn margin_used(&self) -> f64 { self.pos.iter().map(|(_, p)| p.margin).sum() }

    /// 포지션마다 (번호, 청산까지 거리 % — 소수 한 자리로 반올림), 가까운 것부터. Python margin_status 의 positions 와 같은 순서.
    pub fn distances(&self, marks: &HashMap<String, f64>) -> Vec<(String, f64)> {
        let Some(st) = self.status(marks) else { return vec![] };
        let mut v: Vec<(String, f64)> = self.pos.iter().filter_map(|(k, _)| st.positions.iter().find(|(q, _)| q == k)).map(|(k, d)| (k.clone(), round(*d, 1))).collect();
        v.sort_by(|a, b| a.1.total_cmp(&b.1));
        v
    }
    /// 가장 가까운 포지션의 청산 거리를 target_pct 로 되돌리는 데 필요한 입금액(0 = 불필요 또는 표시가를 모름 — 모르고 옮기지 않는다). 반올림한 값으로 고르고 계산하는 것까지 Python topup_needed 와 같다.
    pub fn topup_needed(&self, marks: &HashMap<String, f64>, target_pct: f64) -> f64 {
        let (Some(st), Some(p)) = (self.status(marks), self.distances(marks).first().and_then(|(k, _)| self.pos(k))) else { return 0.0 };
        let k = if p.side == Side::Long { 1.0 - DEFAULT_MMR } else { 1.0 + DEFAULT_MMR };
        (target_pct / 100.0 * round(p.qty * marks[&p.symbol], 2) * k + st.maint - st.equity).max(0.0)
    }

    pub fn to_json(&self) -> Value {
        let mut pos = Map::new();
        for (k, p) in &self.pos {
            let mut v = json!({"symbol": p.symbol, "entry_price": p.entry, "quantity": p.qty, "margin_used": p.margin, "leverage": p.lev, "opened_at": py_naive_str(p.opened_us), "entry_fee": p.fee});
            if p.side == Side::Long { v["side"] = "long".into() }                  // Python 은 숏에 side 를 안 적는다
            pos.insert(k.clone(), v);
        }
        let gone: Map<String, Value> = self.gone.iter().map(|(k, g)| (k.clone(), json!({"symbol": g.symbol, "price": g.price, "fee": g.fee, "quantity": g.qty, "side": side_str(g.side), "entry_price": g.entry, "opened_at": py_naive_str(g.opened_us), "liquidated_at": g.gone_us.map(py_naive_str), "waived": g.waived}))).collect();
        json!({"balances": self.bal, "short_positions": pos, "liquidated": gone})
    }

    /// 저장된 상태로 바꾼다(규칙·슬리피지는 그대로). 모양이 이상하면 오류 — 반쯤 읽은 지갑으로 돌지 않는다. 없어도 되는 칸(옛 상태)은 '없음'일 때만 기본값.
    pub fn load(&mut self, v: &Value) -> Res<()> {
        let or = |x: &Value, k: &str, d: f64| if x[k].is_null() { Ok(d) } else { x[k].as_f64().ok_or_else(|| format!("futures wallet {k}: not a number")) };
        let num = |x: &Value, k: &str| x[k].as_f64().ok_or_else(|| format!("futures wallet {k}: not a number"));
        let side = |x: &Value| match x["side"].as_str() { None | Some("short") => Ok(Side::Short), Some("long") => Ok(Side::Long), Some(s) => Err(format!("futures wallet side {s}")) };
        let sym = |x: &Value| x["symbol"].as_str().map(String::from).ok_or("futures wallet has no symbol".to_string());
        let list = |k: &str| match &v[k] { Value::Null => Ok(Map::new()), Value::Object(o) => Ok(o.clone()), _ => Err(format!("futures wallet {k}: odd shape")) };
        let bal = v["balances"].as_object().ok_or("futures wallet has no balances")?.iter().map(|(k, x)| x.as_f64().map(|x| (k.clone(), x)).ok_or(format!("futures wallet {k}: not a number"))).collect::<Res<_>>()?;
        let mut pos = list("short_positions")?.iter().map(|(k, x)| {
            let (sd, lev) = (side(x)?, or(x, "leverage", 1.0)?);
            if lev.fract() != 0.0 || !(1.0..=9.0).contains(&lev) || !self.lev_ok(sd, lev as u8) { return Err(format!("{k}: leverage outside what is allowed {lev}")) }
            Ok((k.clone(), PerpPos { symbol: sym(x)?, side: sd, lev: lev as u8, entry: num(x, "entry_price")?, qty: num(x, "quantity")?, margin: num(x, "margin_used")?,
                                     fee: or(x, "entry_fee", 0.0)?, opened_us: parse_iso(x["opened_at"].as_str().ok_or("futures wallet has no opened_at")?)? }))
        }).collect::<Res<Vec<_>>>()?;
        pos.sort_by_key(|(_, p)| p.opened_us);
        // 연 때·산 값이 없는 것 = 칸이 생기기 전(12-27)의 상태 — 펀딩을 안 넣는다
        let gone = list("liquidated")?.iter().map(|(k, x)| Ok((k.clone(), Liquidated { symbol: sym(x)?, price: num(x, "price")?, fee: num(x, "fee")?, qty: num(x, "quantity")?, side: side(x)?, entry: or(x, "entry_price", 0.0)?,
            opened_us: x["opened_at"].as_str().map_or(Ok(0), parse_iso)?, gone_us: match &x["liquidated_at"] { Value::Null => None, v => Some(parse_iso(v.as_str().ok_or("futures wallet liquidated_at: not a text")?)?) }, waived: or(x, "waived", 0.0)? }))).collect::<Res<Vec<_>>>()?;
        (self.bal, self.pos, self.gone) = (bal, pos, gone);
        Ok(())
    }
}

/// Python round(x, d) — 십진으로 정확히 반올림, 딱 절반이면 짝수. 방금 쓴 글자라 늘 읽힌다.
fn round(x: f64, d: usize) -> f64 { format!("{x:.d$}").parse().unwrap_or(x) }

fn side_str(s: Side) -> &'static str { if s == Side::Long { "long" } else { "short" } }
