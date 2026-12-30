//! TradingView 모의 체결기(strategy.*)를 봉 하나씩 흉내 낸다. 시장가 = 다음 봉 시가(process_orders_on_close 면 그 봉 종가),
//! 지정가·손절 = 봉 안의 길(시가에 가까운 극값부터: 시→고→저→종 또는 시→저→고→종)을 따라 닿는 차례로.
//! 뜻은 TradingView 결과(거래 목록·순이익)와 견줬다 — 어긋나는 곳은 results/lab/pine/.
use crate::rt::{eq, intern, na, Bar, NA_S, S};

const N: f64 = f64::NAN;
#[derive(Clone, Copy, Debug, PartialEq)] pub enum Size { Fixed, Cash, Equity }
#[derive(Clone, Copy, Debug, PartialEq)] pub enum Fee { Percent, Contract, Order }
/// Where inside a bar something was filled: a market order at the open, a price line on the way, the close (process_orders_on_close, immediately).
#[derive(Clone, Copy, Debug, PartialEq)] pub enum At { Open, Line, Close }
/// What the paper engine cannot do (it holds one whole position): seen while running, with the first bar.
pub const ADDS: &str = "buys more of what is held";
pub const PART: &str = "closes only a part";
pub const PRICED: &str = "enters at a limit or stop price";
pub const TRAIL: &str = "uses a stop that trails inside the bar";
pub const MARGIN: &str = "the margin ran short and the position was cut by force (make default_qty_value smaller, or set margin_long and margin_short to 0)";
#[derive(Clone, Debug)]
pub struct Conf {
    pub capital: f64, pub size: Size, pub qty: f64, pub pyramid: f64, pub fee: Fee, pub fee_value: f64, pub slip: f64, pub on_close: bool,
    pub margin: [f64; 2], pub any: bool, pub v6: bool, pub tick: f64, pub lot: f64, pub point: f64,
}
/// strategy.entry·order·close 가 낸 주문. qty NaN = 기본 크기. flip = 값을 정한 진입이 낼 때 뒤집어야 했던 양(낼 때 굳는다),
/// held = 낼 때 같은 쪽으로 들고 있던 양의 증거금, add = 낼 때 같은 쪽에 더하는 주문, site = 닫기를 적은 자리.
#[derive(Clone, Debug)]
struct Order { seq: u64, kind: Kind, id: S, dir: f64, qty: f64, limit: f64, stop: f64, hit: bool, oca: S, oca_type: f64, equity: f64, bar: f64, flip: f64, held: f64, add: bool, site: usize }
#[derive(Clone, Copy, Debug, PartialEq)] enum Kind { Entry, Raw, Close { pct: f64 }, All }
/// strategy.exit 한 자리(id × from_entry).
#[derive(Clone, Debug)]
struct Exit { seq: u64, id: S, from: S, qty: f64, pct: f64, limit: f64, stop: f64, profit: f64, loss: f64, trail: f64, points: f64, offset: f64, wait: Vec<u64>, lots: Vec<u64>, off: bool }
/// 진입 하나와 거기 걸린 청산의 상태. left = 이 진입 몫으로 남은 양(닫히는 차례는 trades 가 정한다).
#[derive(Clone, Debug)]
struct Lot { seq: u64, id: S, price: f64, qty: f64, left: f64, done: Vec<(S, S)>, trail: Vec<((S, S), f64)> }
#[derive(Clone, Debug)]
pub struct Trade { pub id: S, pub dir: f64, pub qty: f64, pub entry: f64, pub entry_bar: f64, pub entry_t: f64, pub fee: f64, pub exit: f64, pub exit_bar: f64, pub exit_t: f64, pub exit_id: S, pub profit: f64, pub best: f64, pub worst: f64, pub entry_at: At, pub exit_at: At, lot: u64, /** 0 에서 0 까지 한 포지션의 번호 */ pub pos: u64 }
/// 봉 시가에 한꺼번에 채우는 시장가 주문들: 채우기 앞의 양·평가액, 그 사이 닫은 주문이 있었나, 그 사이 연 쪽.
#[derive(Clone, Copy, Debug)] struct Batch { size: f64, equity: f64, closed: bool, opened: f64 }
#[derive(Clone, Copy, PartialEq, Debug)] enum Who { Order(u64), Exit(u64, u64) }
#[derive(Clone, Copy, PartialEq, Debug)] enum How { Limit, Stop, Arm }

pub struct Broker {
    pub c: Conf, pub open: Vec<Trade>, pub closed: Vec<Trade>, orders: Vec<Order>, exits: Vec<Exit>, lots: Vec<Lot>, seq: u64, pos: u64, b: Bar, bar: f64, now: f64,
    pub net: f64, pub gross: [f64; 2], pub count: [f64; 3], pub allow: f64, pub margin_calls: usize, batch: Option<Batch>, soon: Vec<Order>, at: At,
    /// Things the paper engine cannot do, each with the first bar it happened on.
    pub odd: Vec<(&'static str, f64)>,
}
impl Broker {
    pub fn new(c: Conf) -> Broker { Broker { c, open: vec![], closed: vec![], orders: vec![], exits: vec![], lots: vec![], seq: 0, pos: 0, b: Bar::default(), bar: -1.0, now: N, net: 0.0, gross: [0.0; 2], count: [0.0; 3], allow: 0.0, margin_calls: 0, batch: None, soon: vec![], at: At::Open, odd: vec![] } }
    pub fn size(&self) -> f64 { let q: f64 = self.open.iter().map(|t| t.qty).sum(); if self.open.is_empty() { 0.0 } else { self.grid(q) * self.open[0].dir } }
    pub fn avg(&self) -> f64 { if self.open.is_empty() { return N } self.open.iter().map(|t| t.qty * t.entry).sum::<f64>() / self.open.iter().map(|t| t.qty).sum::<f64>() }
    pub fn open_profit(&self) -> f64 { self.open.iter().map(|t| (self.now - t.entry) * t.qty * t.dir * self.c.point).sum() }
    /// 열린 거래가 들어갈 때 낸 수수료(net 에서는 이미 뺐다).
    pub fn paid(&self) -> f64 { self.open.iter().map(|t| t.fee).sum() }
    pub fn equity(&self) -> f64 { self.c.capital + self.net + self.open_profit() }
    pub fn entry_name(&self) -> S { self.open.last().map_or("", |t| t.id) }
    pub fn one(&self, open: bool, k: f64) -> Option<&Trade> { let v = if open { &self.open } else { &self.closed }; if k >= 0.0 { v.get(k as usize) } else { None } }
    pub fn trade(&self, open: bool, k: f64, f: impl FnOnce(&Trade) -> f64) -> f64 { self.one(open, k).map_or(N, f) }
    pub fn trade_s(&self, open: bool, k: f64, f: impl FnOnce(&Trade) -> S) -> S { self.one(open, k).map_or(NA_S, f) }
    /// 열린 거래의 손익 — 지금 닫을 때 낼 수수료까지 뺀다.
    pub fn profit_open(&self, t: &Trade) -> f64 { (self.now - t.entry) * t.qty * t.dir * self.c.point - t.fee - self.fee(t.qty, self.now) }

    fn grid(&self, q: f64) -> f64 { (q / self.c.lot).round() * self.c.lot }
    fn floor(&self, q: f64) -> f64 { let n = q / self.c.lot; let r = n.round(); (if (n - r).abs() < 1e-6 { r } else { n.floor() }) * self.c.lot }
    fn slip(&self, dir: f64) -> f64 { dir * self.c.slip * self.c.tick }
    /// 사는 지정가·파는 손절 = 내림, 파는 지정가·사는 손절 = 올림(눈금의 1e-4 안이면 그 눈금).
    /// 눈금에 맞춘 값. 이미 눈금 위면 그 값 그대로(다시 곱하면 마지막 비트가 달라져 시가 체결이 시가와 다르다).
    fn snap(&self, p: f64) -> f64 { let q = (p / self.c.tick).round() * self.c.tick; if (q - p).abs() <= p.abs() * 1e-12 { p } else { q } }
    fn tick(&self, p: f64, up: bool) -> f64 { if na(p) { return N } let n = p / self.c.tick; (if up { (n - 1e-4).ceil() } else { (n + 1e-4).floor() }) * self.c.tick }
    fn unit(&self, p: f64) -> f64 { let p = p * self.c.point; match self.c.fee { Fee::Percent => p * (1.0 + self.c.fee_value / 100.0), Fee::Contract => p + self.c.fee_value, Fee::Order => p } }
    /// 기본 크기의 돈은 유효숫자 열 자리로 맞춘 뒤 나눈다.
    fn ten(x: f64) -> f64 { if !(x > 0.0) { return x } let s = 10f64.powf(9.0 - x.log10().floor()); (x * s + 0.5).floor() / s }
    /// 기본 크기로 이 값에 살 때의 양.
    fn default_qty(&self, p: f64, equity: f64) -> f64 {
        let money = match self.c.size { Size::Fixed => return self.floor(self.c.qty), Size::Cash => return self.floor_money(Self::ten(self.c.qty) / (p * self.c.point)), Size::Equity => equity * self.c.qty / 100.0 };
        self.floor_money(Self::ten(if self.c.fee == Fee::Order { money - self.c.fee_value } else { money }).max(0.0) / self.unit(p))
    }
    fn floor_money(&self, q: f64) -> f64 { if q.is_finite() { (q / self.c.lot * (1.0 + 1e-11)).floor() * self.c.lot } else { 0.0 } }
    fn margin_of(&self, dir: f64) -> f64 { self.c.margin[usize::from(dir < 0.0)] / 100.0 }
    fn next(&mut self) -> u64 { self.seq += 1; self.seq }

    fn note(&mut self, what: &'static str) { if !self.odd.iter().any(|o| o.0 == what) { self.odd.push((what, self.bar)) } }

    // ── what the paper engine asks (M107.4b) ──
    /// This book after one more bar that opens and stays at p — the position the waiting orders lead to. Its finished trades are left out.
    pub fn next_open(&self, p: f64) -> Broker {
        let mut k = Broker { c: self.c.clone(), open: self.open.clone(), closed: vec![], orders: self.orders.clone(), exits: self.exits.clone(), lots: self.lots.clone(), soon: self.soon.clone(), odd: self.odd.clone(), ..*self };
        k.on_bar(Bar { t: self.b.t, o: p, h: p, l: p, c: p, v: 0.0 }, self.bar + 1.0);
        k
    }
    /// (limit, stop) that close the whole position, NaN = none. Err = the lines are for a part of it or follow the price.
    pub fn guard_lines(&self) -> Result<(f64, f64), &'static str> {
        let Some(d) = self.open.first().map(|t| t.dir) else { return Ok((N, N)) };
        let mut out = None;
        for e in self.exits.iter().filter(|e| !e.off) {
            for l in self.lots.iter().filter(|l| l.left > 0.0 && e.lots.contains(&l.seq) && !l.done.contains(&(e.id, e.from))) {
                let Some(q) = self.share(e.seq, l.seq) else { continue };
                let (limit, stop, arm, _) = self.lines(e, l, d);
                if !na(arm) || l.trail.iter().any(|t| t.0 == (e.id, e.from)) { return Err(TRAIL) }
                if na(limit) && na(stop) { continue }
                if self.lots.len() > 1 || q < l.left - self.c.lot * 0.5 { return Err(PART) }      // `share` never gives one lot whole to two exits
                out = Some((limit, stop));
            }
        }
        Ok(out.unwrap_or((N, N)))
    }

    // ── 스크립트가 부르는 것 ──
    fn drop_order(&mut self, id: S) { self.orders.retain(|o| !(matches!(o.kind, Kind::Entry | Kind::Raw) && o.id == id)) }
    /// 이미 낸 시장가 주문이 다 채워진 뒤의 (포지션, 남는 진입 몫의 수) — 새 진입이 더하는 것인지 뒤집는 것인지는 이것으로 본다.
    fn ahead(&self) -> (f64, usize) {
        let mut size = self.size();
        let mut left: Vec<(S, f64)> = self.lots.iter().map(|l| (l.id, l.left)).collect();
        for o in self.orders.iter().chain(&self.soon).filter(|o| na(o.limit) && na(o.stop)) {
            let mut q = match o.kind { Kind::All => size.abs(), Kind::Close { pct } if na(pct) => left.iter().filter(|l| l.0 == o.id).map(|l| l.1).sum(), Kind::Close { pct } => pct, _ => o.qty };
            match o.kind {
                Kind::Entry => size = if size * o.dir >= 0.0 { size + o.dir * q } else { o.dir * q },
                Kind::Raw => size += o.dir * q,
                _ => {
                    if size * o.dir < 0.0 { size = o.dir * (q - size.abs()).min(0.0) }
                    for l in left.iter_mut().filter(|l| o.kind == Kind::All || l.0 == o.id) { let x = q.min(l.1); l.1 -= x; q -= x }
                }
            }
        }
        (self.grid(size), left.iter().filter(|l| l.1 > self.c.lot * 0.5).count())
    }
    fn place(&mut self, kind: Kind, id: S, dir: f64, qty: f64, limit: f64, stop: f64, oca: S, oca_type: f64) {
        let old = self.orders.iter().find(|o| o.kind == kind && o.id == id).map(|o| (o.seq, o.bar));
        self.drop_order(id);
        let plain = na(qty);
        if !plain && !(qty >= 0.0 && qty.is_finite()) { return }
        let (limit, stop) = (self.tick(limit, dir < 0.0), self.tick(stop, dir > 0.0));
        let equity = self.equity();
        let market = na(limit) && na(stop);
        let pos = self.size();
        let (ahead, count) = self.ahead();
        if kind == Kind::Entry && ahead * dir > 0.0 && count as f64 >= self.c.pyramid.max(1.0) { return }
        // 지금 체결된다면의 값 — 시장가는 이 값으로 크기를 정한다
        let p = if market { self.now + self.slip(dir) } else if !na(stop) { if (self.now - stop) * dir >= 0.0 { self.now + self.slip(dir) } else { stop + self.slip(dir) } } else if (limit - self.now) * dir >= 0.0 { self.now } else { limit };
        let q = if plain { self.default_qty(p, equity) } else { self.floor(qty) };
        let m = self.margin_of(dir);
        let held = if pos * dir > 0.0 { pos.abs() } else { 0.0 };
        let mut q = q;
        if m > 0.0 && (q * p + held * self.now) * self.c.point * m > equity * (1.0 + 1e-11) && q > 0.0 {      // 증거금이 모자라면 새로 열지 못한다. 반대 포지션은 닫는다
            if pos * dir >= 0.0 || !market { return }
            q = 0.0;
        }
        if q == 0.0 && pos * dir >= 0.0 { return }
        // 이 봉에 같은 이름으로 낸 주문을 고쳐 쓰는 것이면 뒤집을 양은 이미 앞 주문이 썼다
        let again = old.is_some_and(|o| o.1 == self.bar);
        let flip = if kind == Kind::Entry && !market && ahead * dir < 0.0 && !again { ahead.abs() } else { 0.0 };
        let (held, add, bar) = (held * self.now * self.c.point * m, ahead * dir > 0.0, self.bar);
        let seq = match old { Some(s) => s.0, None => self.next() };
        self.orders.push(Order { bar, flip, held, add, site: 0, seq, kind, id, dir, qty: if plain && !market && self.c.size != Size::Fixed { N } else { q }, limit, stop, hit: false, oca, oca_type, equity });
        self.orders.sort_by_key(|o| o.seq);
    }
    pub fn entry(&mut self, id: S, long: bool, qty: f64, limit: f64, stop: f64, oca: S, oca_type: f64) { self.place(Kind::Entry, id, if long { 1.0 } else { -1.0 }, qty, limit, stop, oca, oca_type) }
    pub fn order(&mut self, id: S, long: bool, qty: f64, limit: f64, stop: f64, oca: S, oca_type: f64) { self.place(Kind::Raw, id, if long { 1.0 } else { -1.0 }, qty, limit, stop, oca, oca_type) }
    pub fn close(&mut self, id: S, qty: f64, pct: f64, now: bool, site: usize) {
        let left: f64 = self.lots.iter().filter(|l| l.id == id).map(|l| l.left).sum();
        if left <= 0.0 { return }
        let q = if !na(qty) { self.floor(qty.min(left)) } else if !na(pct) { let q = self.floor(left * pct / 100.0); if q == 0.0 { self.c.lot.min(left) } else { q } } else { N };
        // v5 는 이름마다 한 자리: 이 봉에 먼저 낸 닫기가 남길 양까지만 닫고, 그 주문은 이것으로 바뀐다
        let first = self.orders.iter().chain(&self.soon).find_map(|o| match o.kind { Kind::Close { pct } if !self.c.v6 && o.id == id && o.bar == self.bar => Some(if na(pct) { left } else { pct }), _ => None });
        let q = match first { Some(x) => { let room = self.grid(left - x); if room <= 0.0 { return } if na(q) { room } else { q.min(room) } } None => q };
        self.market_close(Kind::Close { pct: q }, id, now, site);
    }
    pub fn close_all(&mut self, now: bool, site: usize) { if !self.open.is_empty() { self.market_close(Kind::All, "", now, site) } }
    fn market_close(&mut self, kind: Kind, id: S, now: bool, site: usize) {
        let dir = -self.size().signum();
        // v6 는 적은 자리마다 하나씩 쌓인다
        let site = if self.c.v6 { site } else { 0 };
        self.orders.retain(|o| !(o.id == id && o.site == site && matches!((o.kind, kind), (Kind::Close { .. }, Kind::Close { .. }) | (Kind::All, Kind::All))));
        let seq = self.next();
        let o = Order { seq, kind, id, dir, qty: N, limit: N, stop: N, hit: false, oca: "", oca_type: 0.0, equity: N, bar: self.bar, flip: 0.0, held: 0.0, add: false, site };
        if now { self.soon.push(o) } else { self.orders.push(o) }
    }
    pub fn exit(&mut self, id: S, from: S, qty: f64, pct: f64, [profit, limit, loss, stop]: [f64; 4], [trail, points, offset]: [f64; 3]) {
        let from = if from == NA_S { "" } else { from };
        let pos = self.size();
        let wait: Vec<u64> = self.orders.iter().filter(|o| matches!(o.kind, Kind::Entry | Kind::Raw) && (!from.is_empty() && o.id == from || from.is_empty() && (pos == 0.0 || o.dir == pos.signum()))).map(|o| o.seq).collect();
        let lots: Vec<u64> = self.lots.iter().filter(|l| from.is_empty() || l.id == from).map(|l| l.seq).collect();
        let old = self.exits.iter().position(|e| e.id == id && e.from == from);
        let mut seq = None;
        let old = old.map(|k| self.exits.remove(k));
        if let Some(e) = &old { seq = Some(e.seq) }
        if wait.is_empty() && lots.is_empty() { return }
        // 값이 모두 na 면 채워질 일은 없지만 제 몫은 붙잡고 있는다. 폭을 안 적은 따라가는 손절은 폭 0, 틱 수의 소수점 아래는 버린다
        let offset = if na(offset) { 0.0 } else { offset.trunc().max(0.0) };
        let (mut profit, mut loss, mut points) = (profit, loss, points);
        if !self.c.v6 { if !na(limit) { profit = N } if !na(stop) { loss = N } if !na(trail) { points = N } }
        let seq = match seq { Some(s) => s, None => self.next() };
        self.exits.push(Exit { seq, id, from, qty, pct: if na(pct) { 100.0 } else { pct }, limit, stop, profit, loss, trail, points, offset, wait, lots, off: false });
        // 따라가는 손절의 상태는 켜지는 값을 그대로 다시 냈을 때만 이어진다. 바뀌었거나 처음이면 이 봉 종가에서 새로 본다
        let same = old.is_some_and(|o| if na(points) { na(o.points) && o.trail == trail } else { o.points == points });
        let (e, d) = (self.exits.last().expect("just put in").clone(), pos.signum());
        for k in 0..self.lots.len() {
            if !e.lots.contains(&self.lots[k].seq) { continue }
            if !same { self.lots[k].trail.retain(|t| t.0 != (id, from)) }
            let arm = self.lines(&e, &self.lots[k], d).2;
            if (self.b.c - arm) * d >= 0.0 && !self.lots[k].trail.iter().any(|t| t.0 == (id, from)) { let c = self.b.c; self.lots[k].trail.push(((id, from), c)) }
        }
        self.exits.sort_by_key(|e| e.seq);
    }
    pub fn allow_only(&mut self, dir: S) { self.allow = match dir { "long" => 1.0, "short" => -1.0, "all" => 0.0, _ => panic!("strategy.risk.allow_entry_in({dir:?})") } }
    pub fn default_entry_qty(&self, p: f64) -> f64 { self.default_qty(self.tick(p + 0.5 * self.c.tick, false), self.equity()) }
    pub fn cancel(&mut self, id: S) { self.drop_order(id); self.exits.retain(|e| e.id != id); self.orders.retain(|o| !(matches!(o.kind, Kind::Close { .. }) && o.id == id)) }
    pub fn cancel_all(&mut self) { self.orders.clear(); self.exits.clear() }

    // ── 체결 ──
    fn fee(&self, q: f64, p: f64) -> f64 { match self.c.fee { Fee::Percent => q * p * self.c.point * self.c.fee_value / 100.0, Fee::Contract => q * self.c.fee_value, Fee::Order => self.c.fee_value } }
    /// 먼저 연 거래부터(또는 고른 진입의 거래만) q 만큼 닫는다.
    fn reduce(&mut self, mut q: f64, p: f64, id: S, only: Option<u64>) {
        let whole = q;
        let mut k = 0;
        while q > self.c.lot * 0.5 && k < self.open.len() {
            if only.is_some_and(|l| self.open[k].lot != l) { k += 1; continue }
            let have = self.open[k].qty;
            let part = q.min(have);
            let fee = if self.c.fee == Fee::Order { self.c.fee_value * part / whole } else { self.fee(part, p) };
            let mut t = self.open[k].clone();
            let share = t.fee * part / have;
            t.qty = self.grid(part);
            t.fee = share + fee;
            t.profit = (p - t.entry) * t.qty * t.dir * self.c.point - t.fee;
            (t.exit, t.exit_bar, t.exit_t, t.exit_id, t.exit_at) = (p, self.bar, self.b.t, id, self.at);
            self.net += t.profit + share;      // 들어갈 때의 수수료는 연 날 이미 뺐다
            self.gross[usize::from(t.profit < 0.0)] += t.profit.abs();
            self.count[if t.profit > 0.0 { 0 } else if t.profit < 0.0 { 1 } else { 2 }] += 1.0;
            self.closed.push(t);
            q = self.grid(q - part);
            if have - part > self.c.lot * 0.5 { self.open[k].qty = self.grid(have - part); self.open[k].fee -= share; k += 1 } else { self.open.remove(k); }
        }
        if !self.open.is_empty() { self.note(PART) }
    }
    /// 진입 몫의 장부에서 q 를 앞에서부터 뺀다.
    fn spend(&mut self, mut q: f64, pick: impl Fn(&Lot) -> bool) { for l in self.lots.iter_mut().filter(|l| pick(l)) { let x = q.min(l.left); l.left -= x; q -= x } }
    fn begin(&mut self, o: &Order, q: f64, p: f64) {
        if q < self.c.lot * 0.5 { return }
        let fee = self.fee(q, p);
        self.net -= fee;
        if self.open.is_empty() { self.pos += 1 } else { self.note(ADDS) }
        if !(na(o.limit) && na(o.stop)) { self.note(PRICED) }
        self.open.push(Trade { id: o.id, dir: o.dir, qty: self.grid(q), entry: p, entry_bar: self.bar, entry_t: self.b.t, fee, exit: N, exit_bar: N, exit_t: N, exit_id: "", profit: N, best: p, worst: p, entry_at: self.at, exit_at: self.at, lot: o.seq, pos: self.pos });
        for e in &mut self.exits { if e.from.is_empty() || e.from == o.id { let alive = self.lots.iter().any(|l| l.left > 0.0 && e.lots.contains(&l.seq)); if e.wait.contains(&o.seq) || alive { e.lots.push(o.seq) } } }
        self.lots.push(Lot { seq: o.seq, id: o.id, price: p, qty: q, left: q, done: vec![], trail: vec![] });
    }
    fn fill(&mut self, o: &Order, p: f64) {
        let p = self.snap(p);
        self.orders.retain(|x| x.seq != o.seq);
        let pos = self.size();
        let old = std::mem::replace(&mut self.now, p);
        // 닫으라고 낸 뒤 앞 주문이 이미 뒤집었으면 닫을 것이 없다
        if matches!(o.kind, Kind::All | Kind::Close { .. }) && pos * o.dir >= 0.0 { self.now = old; return }
        match o.kind {
            Kind::All => { if let Some(b) = &mut self.batch { b.closed = true } self.reduce(pos.abs(), p, "Close all", None); self.lots.clear() }
            Kind::Close { pct: q } => {
                let left: f64 = self.lots.iter().filter(|l| l.id == o.id).map(|l| l.left).sum();
                let q = if na(q) { left } else { q.min(left) }.min(pos.abs());
                if let Some(b) = &mut self.batch { b.closed = true }
                if self.c.any { let v: Vec<(u64, f64)> = self.lots.iter().filter(|l| l.id == o.id).map(|l| (l.seq, l.left)).collect(); let mut r = q; for (s, x) in v { let x = x.min(r); self.reduce(x, p, o.id, Some(s)); r -= x } }
                else { self.reduce(q, p, intern(&format!("Close entry(s) order {}", o.id)), None) }
                self.spend(q, |l| l.id == o.id);
            }
            Kind::Entry | Kind::Raw => {
                if o.kind == Kind::Entry && pos * o.dir > 0.0 && o.stop.is_nan() && o.limit.is_nan() && self.lots.len() as f64 >= self.c.pyramid.max(1.0) { self.now = old; return }
                let mut q = if o.qty.is_nan() { self.default_qty(p, o.equity) } else { o.qty };
                let market = na(o.limit) && na(o.stop);
                let flip = pos * o.dir < 0.0;
                // 시장가 진입은 채울 때의 반대 포지션을 모두 닫고 q 를 연다. 나머지는 낸 양에서 닫은 만큼을 뺀 것만 연다
                let net = o.kind == Kind::Raw || o.add || !market;
                if !market { q = self.grid(q + o.flip) }
                let back = if !flip { 0.0 } else if net { q.min(pos.abs()) } else { pos.abs() };
                if net { q = self.grid(q - back) }
                if q > 0.0 && (market || !flip || o.kind == Kind::Raw) {
                    if market { self.now = old }
                    let room = self.room(o, pos, q, p);
                    self.now = p;
                    if !room {      // 낼 때는 됐지만 채울 값에서 모자라면 통째로 거절 — 반대 포지션도 그대로 남고 그 청산은 다시 낼 때까지 쉰다
                        if flip && market {
                            self.orders.retain(|x| !(matches!(x.kind, Kind::Close { .. } | Kind::All) && x.dir == o.dir));
                            for e in &mut self.exits { e.off |= !e.lots.is_empty() }
                        }
                        self.now = old;
                        return;
                    }
                }
                if flip { self.reduce(back, p, o.id, None); if back < pos.abs() - self.c.lot * 0.5 { self.spend(back, |_| true) } else { self.lots.clear() } }
                if o.kind == Kind::Raw || self.allow == 0.0 || self.allow == o.dir { self.begin(o, q, p); if let Some(b) = &mut self.batch { if o.kind == Kind::Entry && market { b.opened = o.dir } } }
            }
        }
        if o.oca_type > 0.0 && !o.oca.is_empty() && o.oca != NA_S {
            let (g, t, q) = (o.oca, o.oca_type, o.qty);
            if t == 1.0 { self.orders.retain(|x| x.oca != g) } else { for x in self.orders.iter_mut().filter(|x| x.oca == g) { x.qty -= q } self.orders.retain(|x| x.oca != g || x.qty > 0.0 || x.qty.is_nan()) }
        }
    }
    /// 채운 뒤의 포지션을 이 값에서 증거금으로 받칠 수 있나. q = 새로 여는 양.
    fn room(&self, o: &Order, pos: f64, q: f64, p: f64) -> bool {
        let m = self.margin_of(o.dir) * self.c.point;
        if m == 0.0 { return true }
        let over = |need: f64, equity: f64| need - equity > equity.abs() * 1e-11;
        let held = if pos * o.dir > 0.0 { pos.abs() } else { 0.0 };
        let equity = self.equity();
        // 같은 봉에 막 연 것을 뒤집을 때는 두 쪽의 증거금이 함께 든다
        if let Some(b) = self.batch { if o.kind == Kind::Entry && b.opened * o.dir < 0.0 && pos * o.dir < 0.0 { return !over((pos.abs() + q) * p * m, equity) } }
        let ok = if held > 0.0 && o.add && eq(held * o.held.signum(), pos.abs()) && self.batch.is_some_and(|b| b.size == pos) { !over(o.held + q * p * m, o.equity) } else { !over((held + q) * p * m, equity) };
        ok || self.batch.is_some_and(|b| {
            let start = if b.size * o.dir > 0.0 { b.size.abs() } else { 0.0 };
            o.kind == Kind::Entry && b.closed && b.size * o.dir < 0.0 || b.size != pos && !over((start + q) * p * m, b.equity)
        })
    }
    fn fill_exit(&mut self, e: u64, lot: u64, p: f64) {
        let p = self.snap(p);
        let Some(q) = self.share(e, lot) else { return };
        let Some(x) = self.exits.iter().find(|x| x.seq == e).cloned() else { return };
        self.now = p;
        self.reduce(q, p, x.id, if self.c.any { Some(lot) } else { None });
        if let Some(l) = self.lots.iter_mut().find(|l| l.seq == lot) { l.left -= q; l.done.push((x.id, x.from)) }
    }
    /// 이 청산이 이 진입에서 닫을 양. 먼저 낸 청산이 잡아 둔 몫은 뺀다.
    fn share(&self, e: u64, lot: u64) -> Option<f64> {
        let l = self.lots.iter().find(|l| l.seq == lot)?;
        let mut left = l.left;
        for x in self.exits.iter().filter(|x| x.lots.contains(&lot) && !l.done.contains(&(x.id, x.from))) {
            let want = if na(x.qty) { let q = self.floor(l.qty * x.pct / 100.0); if q == 0.0 { self.c.lot } else { q } } else { self.floor(x.qty) };
            let q = want.min(left);
            if x.seq == e { return (q > self.c.lot * 0.5).then_some(q) }
            left -= q;
        }
        None
    }
    fn tidy(&mut self) {
        let lot = self.c.lot;
        self.lots.retain(|l| l.left > lot * 0.5);
        if self.open.is_empty() { self.lots.clear() }
        let (lots, orders) = (&self.lots, &self.orders);
        self.exits.retain(|e| lots.iter().any(|l| e.lots.contains(&l.seq)) || e.wait.iter().any(|s| orders.iter().any(|o| o.seq == *s)));
        let flat = self.open.is_empty();
        self.orders.retain(|o| !(flat && matches!(o.kind, Kind::Close { .. } | Kind::All)));
    }
    /// 청산 하나가 진입 하나에 거는 선: (지정가, 손절, 따라가는 손절이 켜지는 값, 따라가는 폭).
    fn lines(&self, e: &Exit, l: &Lot, d: f64) -> (f64, f64, f64, f64) {
        let t = self.c.tick;
        let near = |a: f64, b: f64, hi: bool| if na(a) { b } else if na(b) { a } else if hi == (d > 0.0) { a.max(b) } else { a.min(b) };
        let limit = near(e.limit, if na(e.profit) { N } else { l.price + d * e.profit * t }, false);
        let stop = near(e.stop, if na(e.loss) { N } else { l.price - d * e.loss * t }, true);
        let arm = near(e.trail, if na(e.points) { N } else { l.price + d * e.points * t }, false);
        (self.tick(limit, d > 0.0), self.tick(stop, d < 0.0), self.tick(arm, d > 0.0), e.offset * t)
    }
    /// p 에서 q 로 가는 동안(p = q 면 그 자리에서) 닿는 주문을 차례로 채운다. at = 이 값에 이미 넘어선 선은 p 에 채운다.
    fn leg(&mut self, mut p: f64, q: f64) {
        for _ in 0..10_000 {
            let mut best: Option<(f64, f64, u64, Who, How)> = None;      // (거리, 이미 넘은 선은 선까지의 거리, 차례, 누구, 어떻게)
            // d = 주문의 방향, v = 선. 손절은 값이 그쪽으로 넘으면, 지정가는 반대쪽으로 넘으면.
            let mut see = |v: f64, d: f64, how: How, seq: u64, who: Who| {
                if na(v) { return }
                let side = if how == How::Stop { d } else { -d };
                let far = (v - p) * side;
                let dist = if far <= 0.0 { 0.0 } else if (q - v) * side >= 0.0 { far } else { return };
                let key = (dist, if far < 0.0 { -far } else { 0.0 }, seq, who, how);
                if best.is_none_or(|b| (key.0, key.1, key.2) < (b.0, b.1, b.2)) { best = Some(key) }
            };
            for o in &self.orders {
                if na(o.limit) && na(o.stop) { continue }
                if !na(o.stop) && !o.hit { see(o.stop, o.dir, How::Stop, o.seq, Who::Order(o.seq)) } else { see(o.limit, o.dir, How::Limit, o.seq, Who::Order(o.seq)) }
            }
            if let Some(d) = self.open.first().map(|t| t.dir) {
                for e in self.exits.iter().filter(|e| !e.off) {
                    for l in self.lots.iter().filter(|l| l.left > 0.0 && e.lots.contains(&l.seq) && !l.done.contains(&(e.id, e.from)) && self.share(e.seq, l.seq).is_some()) {
                        let (limit, stop, arm, off) = self.lines(e, l, d);
                        let who = Who::Exit(e.seq, l.seq);
                        see(limit, -d, How::Limit, e.seq, who);
                        see(stop, -d, How::Stop, e.seq, who);
                        match l.trail.iter().find(|t| t.0 == (e.id, e.from)) { Some(t) => see(self.tick(t.1 - d * off, d < 0.0), -d, How::Stop, e.seq, who), None => see(arm, -d, How::Arm, e.seq, who) }
                    }
                }
            }
            let to = match best { Some(b) => p + (q - p).signum() * b.0, None => q };
            self.trail(to);
            let Some((_, _, _, who, how)) = best else { return };
            p = to;
            match (who, how) {
                (Who::Exit(e, l), How::Arm) => { let k = self.exits.iter().find(|x| x.seq == e).map(|x| (x.id, x.from)); if let (Some(k), Some(l)) = (k, self.lots.iter_mut().find(|x| x.seq == l)) { l.trail.push((k, p)) } }
                (Who::Exit(e, l), _) => { let d = -self.size().signum(); self.fill_exit(e, l, if how == How::Stop { p + self.slip(d) } else { p }); self.tidy() }
                (Who::Order(s), _) => {
                    let Some(k) = self.orders.iter().position(|o| o.seq == s) else { return };
                    if how == How::Stop && !na(self.orders[k].limit) { self.orders[k].hit = true; continue }
                    let o = self.orders[k].clone();
                    self.fill(&o, if how == How::Stop { p + self.slip(o.dir) } else { p });
                    self.tidy();
                }
            }
        }
        panic!("the fills inside one bar never end");
    }
    fn trail(&mut self, p: f64) {
        let Some(d) = self.open.first().map(|t| t.dir) else { return };
        for l in &mut self.lots { for t in &mut l.trail { if (p - t.1) * d > 0.0 { t.1 = p } } }
        for t in &mut self.open { t.best = if d > 0.0 { t.best.max(p) } else { t.best.min(p) }; t.worst = if d > 0.0 { t.worst.min(p) } else { t.worst.max(p) } }
    }
    fn market(&mut self, p: f64) {
        self.batch = Some(Batch { size: self.size(), equity: self.equity(), closed: false, opened: 0.0 });
        for s in self.orders.iter().filter(|o| na(o.limit) && na(o.stop)).map(|o| o.seq).collect::<Vec<_>>() {
            let Some(o) = self.orders.iter().find(|o| o.seq == s).cloned() else { continue };
            self.fill(&o, p + self.slip(o.dir));
            self.tidy();
        }
        self.batch = None;
    }
    /// 증거금이 모자라면 모자란 양의 네 배를 그 자리에서 닫는다.
    fn margin_call(&mut self, p: f64) {
        let pos = self.size();
        let m = self.margin_of(pos);
        if pos == 0.0 || m == 0.0 { return }
        self.now = p;
        let free = self.equity() - pos.abs() * p * self.c.point * m;
        if free >= 0.0 { return }
        let cover = (free.abs() / m / (p * self.c.point) / self.c.lot).floor() * self.c.lot;
        let q = (if cover == 0.0 { 1.0 } else { 4.0 * cover }).min(pos.abs());
        self.margin_calls += 1;
        self.note(MARGIN);
        let at = self.snap(p + self.slip(-pos.signum()));
        if self.c.any { for l in self.lots.iter().map(|l| (l.seq, l.left)).collect::<Vec<_>>() { let x = q.min(l.1); self.reduce(x, at, "Margin call", Some(l.0)); self.spend(x, |y| y.seq == l.0) } }
        else { self.reduce(q, at, "Margin call", None); self.spend(q, |_| true) }
        for e in &mut self.exits { e.off = false }
        self.tidy();
    }
    /// 새 봉이 끝났다 — 쌓인 주문을 이 봉의 길을 따라 채운다. 스크립트는 그 뒤에 돈다.
    pub fn on_bar(&mut self, b: Bar, bar: f64) {
        (self.b, self.bar, self.at) = (b, bar, At::Open);
        if self.open.is_empty() && self.orders.is_empty() { self.now = b.c; return }
        self.market(b.o);      // 받칠 수 있는지는 앞 봉 종가로 평가한 돈으로 본다 — 시가까지 벌어진 이익은 아직 없다
        (self.now, self.at) = (b.o, At::Line);
        self.leg(b.o, b.o);
        self.margin_call(b.o);
        let up = b.h - b.o < b.o - b.l;      // 시가에 가까운 극값부터
        let (x, y) = if up || eq(b.h - b.o, b.o - b.l) && b.c < b.o { (b.h, b.l) } else { (b.l, b.h) };
        for (k, (p, q)) in [(b.o, x), (x, y), (y, b.c)].into_iter().enumerate() {
            self.leg(p, q);
            let pos = self.size();
            if k < 2 && pos != 0.0 && (if pos < 0.0 { q == b.h } else { q == b.l }) { self.margin_call(q) }
        }
        self.now = b.c;
        self.margin_call(b.c);
        self.now = b.c;
    }
    /// 스크립트가 끝난 뒤. process_orders_on_close 면 종가에 한 번 더.
    pub fn after(&mut self) {
        self.at = At::Close;
        // immediately = true 는 스크립트가 끝난 뒤 이 봉 종가에 — 그 봉의 position_size 는 닫기 전 값이다
        for o in std::mem::take(&mut self.soon) { self.fill(&o, self.b.c + self.slip(o.dir)); self.tidy() }
        if self.c.on_close { let c = self.b.c; self.market(c); self.leg(c, c); self.now = c; }
    }
}
