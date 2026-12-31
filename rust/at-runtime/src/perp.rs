//! Paper wallet for perpetual futures — long and short of the Python exchanges/paper.PaperFuturesExchange (as operation puts it together: 3 layers of slippage, quantity step, minimum amount, funding, cross liquidation).
//! The state JSON (paper_state) has the same shape, so states saved by the old bot still load. Leverage = always 1, only the short of a wallet made with hedge() up to 2 (hedge strategies, user approval 11-19).
use crate::replay::{parse_iso, Res};
use at_core::fill::{mid, paper_fill, py_naive_str, Level, Side as Order};
use at_core::guard::Side;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};

const DEFAULT_MMR: f64 = 0.005;
pub const HEDGE_SHORT_MAX_LEVERAGE: u8 = 2;         // raising it is the user's decision

/// Rules of symbol and exchange (from the spec). min_notional = min_cost (amount) when given, else min_base (smallest quantity, coins) × last price.
#[derive(Clone, Debug, Default)]
pub struct PerpRules { pub qty_step: f64, pub qty_digits: Option<i32>, pub min_cost: f64, pub min_base: f64, pub fee: f64, pub tiers: Vec<[f64; 4]>, pub tier_by_qty: bool, pub liq_fee: Option<f64> }

#[derive(Clone, Debug, PartialEq)]
pub struct PerpFill { pub price: f64, pub qty: f64, pub fee: f64, pub waived: f64, pub until_us: i64 }      // until_us = the last time it was held (the liquidation, if there was one) — funding in the ledger is also counted up to here · waived = the loss a liquidation did not charge to the wallet (the part beyond 0) — added to the ledger's P&L it equals the wallet

#[derive(Clone, Debug, PartialEq)]
pub enum PerpError { Leverage, Insufficient, MinNotional, ZeroQty, BadPrice, NotFound, Refused }

#[derive(Clone, Debug)]
pub struct PerpPos { pub symbol: String, pub side: Side, pub entry: f64, pub qty: f64, pub margin: f64, pub fee: f64, pub opened_us: i64, pub lev: u8 }

#[derive(Clone, Debug)]
struct Liquidated { symbol: String, price: f64, fee: f64, qty: f64, side: Side, entry: f64, opened_us: i64, gone_us: Option<i64>, waived: f64 }

#[derive(Clone, Debug)]
pub struct PerpStatus { pub equity: f64, pub maint: f64, pub notional: f64, pub positions: Vec<(String, f64)> }      // (pid, distance to liquidation in %)

pub struct PerpWallet { bal: BTreeMap<String, f64>, pos: Vec<(String, PerpPos)>, gone: Vec<(String, Liquidated)>, rules: PerpRules, by_symbol: HashMap<String, PerpRules>, mean_bps: f64, jitter_bps: f64, max_lev: u8 }

impl PerpRules {
    /// Rounds a quantity down. qty_digits = Binance (RealBinance._round_qty: down to that many decimals; 0 = the order is refused), else down to the ccxt step (less than one step = 0 = the order is refused — no fill with a quantity the exchange would not take).
    pub fn round(&self, q: f64) -> f64 {
        match self.qty_digits { Some(d) => { let k = 10f64.powi(d); (q * k + 1e-9).floor() / k } None if q < self.qty_step => 0.0, None => round_down(q, self.qty_step) }
    }
}

/// ccxt amount_to_precision (TRUNCATE, TICK_SIZE): rounds down as decimal text (0.3 by steps of 0.1 = 0.3). When that gives 0, ccxt refuses and Python used the quantity as it was.
pub fn round_down(q: f64, step: f64) -> f64 {
    if step <= 0.0 || !q.is_finite() || q <= 0.0 { return q }
    let dec = |x: f64| { let s = format!("{x}"); let (a, b) = s.split_once('.').unwrap_or((&s, "")); (format!("{a}{b}"), b.len()) };
    let ((a, da), (b, db)) = (dec(q), dec(step));
    let d = da.max(db);
    let up = |s: String, k: usize| -> Option<i128> { s.parse::<i128>().ok()?.checked_mul(10i128.checked_pow((d - k) as u32)?) };
    let (Some(n), Some(m)) = (up(a, da), up(b, db)) else { return (q / step).floor() * step };      // more than 38 digits (does not happen)
    let r = n / m * m;
    if r == 0 { return q }
    let s = format!("{r:0>width$}", width = d + 1);
    format!("{}.{}", &s[..s.len() - d], &s[s.len() - d..]).trim_end_matches('.').parse().unwrap_or(q)
}

/// Funding while held = amount × Σ rates (start < settlement ≤ end). As it is for a short, sign turned for a long (exchanges/base.funding_sum).
pub fn funding_sum(events: &[(i64, f64)], notional: f64, side: Side, start_ms: i64, end_ms: i64) -> f64 {
    let t: f64 = events.iter().filter(|(t, _)| start_ms < *t && *t <= end_ms).map(|(_, r)| notional * r).sum();
    if side == Side::Long { -t } else { t }
}

type Book<'a> = (&'a [Level], &'a [Level]);

impl PerpWallet {
    pub fn new(usdt: f64, rules: PerpRules, mean_bps: f64, jitter_bps: f64) -> Self {
        PerpWallet { bal: [("USDT".to_string(), usdt)].into(), pos: vec![], gone: vec![], rules, by_symbol: HashMap::new(), mean_bps, jitter_bps, max_lev: 1 }
    }
    /// Hedge short wallet — the short only, up to HEDGE_SHORT_MAX_LEVERAGE. The wallets of other engines refuse to open or load anything but 1x.
    pub fn hedge(mut self) -> Self { self.max_lev = HEDGE_SHORT_MAX_LEVERAGE; self }
    fn lev_ok(&self, side: Side, lev: u8) -> bool { lev == 1 || (side == Side::Short && (1..=self.max_lev).contains(&lev)) }
    /// A wallet whose symbols differ in quantity step, minimum amount and maintenance margin (engines with several coins). Fee and liquidation cost are the same all over an exchange, so they come from the base rules.
    pub fn with_symbols(mut self, by: HashMap<String, PerpRules>) -> Self { self.by_symbol = by; self }
    fn of(&self, sym: &str) -> &PerpRules { self.by_symbol.get(sym).unwrap_or(&self.rules) }
    pub fn usdt(&self) -> f64 { self.bal.get("USDT").copied().unwrap_or(0.0) }
    fn add(&mut self, x: f64) { *self.bal.entry("USDT".into()).or_insert(0.0) += x }
    pub fn pos(&self, pid: &str) -> Option<&PerpPos> { self.pos.iter().find(|(k, _)| k == pid).map(|(_, p)| p) }
    pub fn ids(&self) -> Vec<String> { self.pos.iter().map(|(k, _)| k.clone()).collect() }
    pub fn liquidated_ids(&self) -> Vec<String> { self.gone.iter().map(|(k, _)| k.clone()).collect() }

    fn min_notional(&self, sym: &str, last: f64) -> f64 { let r = self.of(sym); if r.min_cost > 0.0 { r.min_cost } else { r.min_base * last } }

    /// Is the amount too small for the exchange (a symbol without a perpetual has an endless minimum).
    pub fn too_small(&self, sym: &str, quote: f64, last: f64) -> bool { quote < self.min_notional(sym, last) }

    /// Entry at 1x (amount). last = last price (used as the fill price when one side of the book is empty). ts_us = time of the book and of the entry.
    pub fn open(&mut self, pid: &str, sym: &str, side: Side, quote: f64, book: Book, last: f64, ts_us: i64) -> Result<PerpFill, PerpError> {
        self.open_lev(pid, sym, side, quote, 1, book, last, ts_us)
    }
    /// Entry with leverage: margin = amount ÷ leverage + fee. Refused when the leverage is not allowed.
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
        if self.too_small(sym, qty * price, if last > 0.0 { last } else { price }) { return Err(PerpError::MinNotional) }      // the minimum holds after rounding down to the order step as well. Without a last price, by the fill price
        let fee = qty * price * self.rules.fee;
        let margin = qty * price / lev as f64 + fee;                                       // lock only what was bought (what rounding cut off stays usable)
        self.add(-margin);
        self.pos.push((pid.into(), PerpPos { symbol: sym.into(), side, entry: price, qty, margin, fee, opened_us: ts_us, lev }));
        Ok(PerpFill { price, qty, fee, waived: 0.0, until_us: ts_us })
    }

    /// When that position was opened (also for a liquidated one).
    pub fn opened(&self, pid: &str) -> Option<i64> { self.pos(pid).map(|p| p.opened_us).or_else(|| self.gone.iter().find(|x| x.0 == pid && x.1.opened_us > 0).map(|x| x.1.opened_us)) }      // 0 = an old record from before opening times were kept

    /// Closes all of it. For a position already liquidated (cross) this gives back that fill, once: the price P&L was booked at the liquidation, only the funding for the time held is added here (user decision 7, 12-27).
    /// The loss goes only as far as the money in the wallet — when a part was waived, funding received fills that up first. shortcut: the parts are split by position size, with two positions and funding on one side only it is off by cents.
    pub fn close(&mut self, pid: &str, (bids, asks): Book, last: f64, funding: &[(i64, f64)], ts_us: i64) -> Result<PerpFill, PerpError> {
        if let Some(i) = self.gone.iter().position(|(k, _)| k == pid) {
            let g = self.gone.remove(i).1;
            let until_us = g.gone_us.map_or(ts_us, |t| t.min(ts_us));                   // however late the clearing up, no settlements for a position that was gone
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
            let m = if bids.is_empty() || asks.is_empty() { top.price } else { mid(bids, asks) };      // closes on this side's quote even when the other side is empty (like the spot market_sell)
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

    /// (equity, maintenance margin, sum of amounts). None when any mark price is missing — then no liquidation is judged.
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

    /// Equity ≤ maintenance margin liquidates every position. Not with an unknown mark price (the engine calls status with the same marks and reports "unknown"). Returns the liquidated pids (the next close gets their fill).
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

    /// Internal transfer (paper): + = in, − = out.
    pub fn transfer(&mut self, usd: f64) { self.add(usd) }

    /// Sum of the margin tied up (with the entry fee, like the Python margin_used).
    pub fn margin_used(&self) -> f64 { self.pos.iter().map(|(_, p)| p.margin).sum() }

    /// Per position (id, distance to liquidation in %, rounded to one decimal), nearest first. Same order as positions in the Python margin_status.
    pub fn distances(&self, marks: &HashMap<String, f64>) -> Vec<(String, f64)> {
        let Some(st) = self.status(marks) else { return vec![] };
        let mut v: Vec<(String, f64)> = self.pos.iter().filter_map(|(k, _)| st.positions.iter().find(|(q, _)| q == k)).map(|(k, d)| (k.clone(), round(*d, 1))).collect();
        v.sort_by(|a, b| a.1.total_cmp(&b.1));
        v
    }
    /// What has to be paid in to bring the nearest position's distance to liquidation back to target_pct (0 = nothing needed, or a mark price is unknown — nothing is moved blindly). Like the Python topup_needed it chooses and calculates with the rounded value.
    pub fn topup_needed(&self, marks: &HashMap<String, f64>, target_pct: f64) -> f64 {
        let (Some(st), Some(p)) = (self.status(marks), self.distances(marks).first().and_then(|(k, _)| self.pos(k))) else { return 0.0 };
        let k = if p.side == Side::Long { 1.0 - DEFAULT_MMR } else { 1.0 + DEFAULT_MMR };
        (target_pct / 100.0 * round(p.qty * marks[&p.symbol], 2) * k + st.maint - st.equity).max(0.0)
    }

    pub fn to_json(&self) -> Value {
        let mut pos = Map::new();
        for (k, p) in &self.pos {
            let mut v = json!({"symbol": p.symbol, "entry_price": p.entry, "quantity": p.qty, "margin_used": p.margin, "leverage": p.lev, "opened_at": py_naive_str(p.opened_us), "entry_fee": p.fee});
            if p.side == Side::Long { v["side"] = "long".into() }                  // Python wrote no side for a short
            pos.insert(k.clone(), v);
        }
        let gone: Map<String, Value> = self.gone.iter().map(|(k, g)| (k.clone(), json!({"symbol": g.symbol, "price": g.price, "fee": g.fee, "quantity": g.qty, "side": side_str(g.side), "entry_price": g.entry, "opened_at": py_naive_str(g.opened_us), "liquidated_at": g.gone_us.map(py_naive_str), "waived": g.waived}))).collect();
        json!({"balances": self.bal, "short_positions": pos, "liquidated": gone})
    }

    /// Takes over a saved state (rules and slippage stay). An odd shape is an error — do not run with a wallet read by half. Fields that may be missing (old states) get their default only when they are absent.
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
        // without opening time or entry price = a state from before those fields existed (12-27) — no funding is added
        let gone = list("liquidated")?.iter().map(|(k, x)| Ok((k.clone(), Liquidated { symbol: sym(x)?, price: num(x, "price")?, fee: num(x, "fee")?, qty: num(x, "quantity")?, side: side(x)?, entry: or(x, "entry_price", 0.0)?,
            opened_us: x["opened_at"].as_str().map_or(Ok(0), parse_iso)?, gone_us: match &x["liquidated_at"] { Value::Null => None, v => Some(parse_iso(v.as_str().ok_or("futures wallet liquidated_at: not a text")?)?) }, waived: or(x, "waived", 0.0)? }))).collect::<Res<Vec<_>>>()?;
        (self.bal, self.pos, self.gone) = (bal, pos, gone);
        Ok(())
    }
}

/// Python round(x, d) — rounds the decimal value exactly, half to even. It reads text just written, so it always parses.
fn round(x: f64, d: usize) -> f64 { format!("{x:.d$}").parse().unwrap_or(x) }

fn side_str(s: Side) -> &'static str { if s == Side::Long { "long" } else { "short" } }
