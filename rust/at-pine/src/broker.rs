//! Imitates the TradingView paper broker (strategy.*) bar by bar. Market orders = the next bar's open (with process_orders_on_close that bar's close),
//! limits and stops = in the order they are touched on the path inside the bar (first the extreme nearer to the open: open→high→low→close or open→low→high→close).
//! The meaning was compared with TradingView results (trade lists, net profit) — where they differ is in results/lab/pine/.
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
/// An order made by strategy.entry, order or close. qty NaN = the default size. flip = the amount a priced entry had to reverse when it was placed (fixed then),
/// held = margin of what was held on the same side when it was placed, add = an order that added to the same side when placed, site = the place in the script where the close is written.
#[derive(Clone, Debug)]
struct Order { seq: u64, kind: Kind, id: S, dir: f64, qty: f64, limit: f64, stop: f64, hit: bool, oca: S, oca_type: f64, equity: f64, bar: f64, flip: f64, held: f64, add: bool, site: usize }
#[derive(Clone, Copy, Debug, PartialEq)] enum Kind { Entry, Raw, Close { pct: f64 }, All }
/// One strategy.exit (id × from_entry).
#[derive(Clone, Debug)]
struct Exit { seq: u64, id: S, from: S, qty: f64, pct: f64, limit: f64, stop: f64, profit: f64, loss: f64, trail: f64, points: f64, offset: f64, wait: Vec<u64>, lots: Vec<u64>, off: bool }
/// One entry and the state of the exits placed on it. left = what is left of this entry's share (trades decides the order of closing).
#[derive(Clone, Debug)]
struct Lot { seq: u64, id: S, price: f64, qty: f64, left: f64, done: Vec<(S, S)>, trail: Vec<((S, S), f64)> }
#[derive(Clone, Debug)]
pub struct Trade { pub id: S, pub dir: f64, pub qty: f64, pub entry: f64, pub entry_bar: f64, pub entry_t: f64, pub fee: f64, pub exit: f64, pub exit_bar: f64, pub exit_t: f64, pub exit_id: S, pub profit: f64, pub best: f64, pub worst: f64, pub entry_at: At, pub exit_at: At, lot: u64, /** number of the position from 0 to 0 */ pub pos: u64 }
/// The market orders filled together at a bar's open: size and equity before filling, whether an order closed something meanwhile, the side opened meanwhile.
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
    /// Fees paid when the open trades were entered (already taken off net).
    pub fn paid(&self) -> f64 { self.open.iter().map(|t| t.fee).sum() }
    pub fn equity(&self) -> f64 { self.c.capital + self.net + self.open_profit() }
    pub fn entry_name(&self) -> S { self.open.last().map_or("", |t| t.id) }
    pub fn one(&self, open: bool, k: f64) -> Option<&Trade> { let v = if open { &self.open } else { &self.closed }; if k >= 0.0 { v.get(k as usize) } else { None } }
    pub fn trade(&self, open: bool, k: f64, f: impl FnOnce(&Trade) -> f64) -> f64 { self.one(open, k).map_or(N, f) }
    pub fn trade_s(&self, open: bool, k: f64, f: impl FnOnce(&Trade) -> S) -> S { self.one(open, k).map_or(NA_S, f) }
    /// P&L of an open trade — with the fee of closing it now taken off as well.
    pub fn profit_open(&self, t: &Trade) -> f64 { (self.now - t.entry) * t.qty * t.dir * self.c.point - t.fee - self.fee(t.qty, self.now) }

    fn grid(&self, q: f64) -> f64 { (q / self.c.lot).round() * self.c.lot }
    /// Down to whole lots. A quantity that is whole but for the rounding error of its size stays as it is.
    fn floor(&self, q: f64) -> f64 { let n = q / self.c.lot; let r = n.round(); (if (n - r).abs() < (n.abs() * 1e-15).max(1e-6) { r } else { n.floor() }) * self.c.lot }
    /// Is q nothing but the rounding error of a quantity as large as `of`? Every 'is anything left' asks here (12-31 and 2027-01-02: a fixed limit left a hundred-millionth of a cheap coin behind, and the next trades went on in a position that was over).
    fn nil(&self, q: f64, of: f64) -> bool { q <= (self.c.lot * 0.5).max(of.abs() * 1e-15) }
    fn slip(&self, dir: f64) -> f64 { dir * self.c.slip * self.c.tick }
    /// The value on the tick grid. One that is on it already stays as it is (multiplying again changes the last bit, and a fill at the open would differ from the open).
    fn snap(&self, p: f64) -> f64 { let q = (p / self.c.tick).round() * self.c.tick; if (q - p).abs() <= p.abs() * 1e-12 { p } else { q } }
    /// The price n ticks up, as a file holds it: 10210 × 0.01 is a hair above 102.1, and a bar whose high is exactly the line would miss it. 10210 ÷ 100 is the nearest number there is.
    fn price(&self, n: f64) -> f64 { let per = (1.0 / self.c.tick).round(); if (per * self.c.tick - 1.0).abs() < 1e-12 { n / per } else { n * self.c.tick } }
    /// A limit to buy or a stop to sell rounds down, a limit to sell or a stop to buy rounds up (within 1e-4 of a tick it is that tick).
    fn tick(&self, p: f64, up: bool) -> f64 { if na(p) { return N } let n = p / self.c.tick; self.price(if up { (n - 1e-4).ceil() } else { (n + 1e-4).floor() }) }
    fn unit(&self, p: f64) -> f64 { let p = p * self.c.point; match self.c.fee { Fee::Percent => p * (1.0 + self.c.fee_value / 100.0), Fee::Contract => p + self.c.fee_value, Fee::Order => p } }
    /// The money of the default size is rounded to ten significant digits before dividing.
    fn ten(x: f64) -> f64 { if !(x > 0.0) { return x } let s = 10f64.powf(9.0 - x.log10().floor()); (x * s + 0.5).floor() / s }
    /// The quantity when buying at this price with the default size.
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
                if self.lots.len() > 1 || !self.nil(l.left - q, l.qty) { return Err(PART) }      // `share` never gives one lot whole to two exits
                out = Some((limit, stop));
            }
        }
        Ok(out.unwrap_or((N, N)))
    }

    // ── What the script calls ──
    fn drop_order(&mut self, id: S) { self.orders.retain(|o| !(matches!(o.kind, Kind::Entry | Kind::Raw) && o.id == id)) }
    /// (position, number of entries with a share left) once all market orders placed so far are filled — this tells whether a new entry adds or reverses.
    fn ahead(&self) -> (f64, usize) {
        let mut size = self.size();
        let held = size;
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
        (self.grid(size), left.iter().filter(|l| !self.nil(l.1, held)).count())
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
        // the price if it filled now — a market order takes its size from this
        let p = if market { self.now + self.slip(dir) } else if !na(stop) { if (self.now - stop) * dir >= 0.0 { self.now + self.slip(dir) } else { stop + self.slip(dir) } } else if (limit - self.now) * dir >= 0.0 { self.now } else { limit };
        let q = if plain { self.default_qty(p, equity) } else { self.floor(qty) };
        let m = self.margin_of(dir);
        let held = if pos * dir > 0.0 { pos.abs() } else { 0.0 };
        let mut q = q;
        if m > 0.0 && (q * p + held * self.now) * self.c.point * m > equity * (1.0 + 1e-11) && q > 0.0 {      // with too little margin nothing new is opened. An opposite position is closed
            if pos * dir >= 0.0 || !market { return }
            q = 0.0;
        }
        if q == 0.0 && pos * dir >= 0.0 { return }
        // when it rewrites an order placed under the same name on this bar, the earlier order has used up the amount to reverse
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
        // v5 has one place per name: it closes only up to what the close placed earlier on this bar would leave, and replaces that order
        let first = self.orders.iter().chain(&self.soon).find_map(|o| match o.kind { Kind::Close { pct } if !self.c.v6 && o.id == id && o.bar == self.bar => Some(if na(pct) { left } else { pct }), _ => None });
        let q = match first { Some(x) => { let room = self.grid(left - x); if room <= 0.0 { return } if na(q) { room } else { q.min(room) } } None => q };
        self.market_close(Kind::Close { pct: q }, id, now, site);
    }
    pub fn close_all(&mut self, now: bool, site: usize) { if !self.open.is_empty() { self.market_close(Kind::All, "", now, site) } }
    fn market_close(&mut self, kind: Kind, id: S, now: bool, site: usize) {
        let dir = -self.size().signum();
        // v6 piles up one for each place in the script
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
        // with all values na it can never fill, but it still holds on to its share. A trailing stop without an offset has offset 0, and fractions of a tick are dropped
        let offset = if na(offset) { 0.0 } else { offset.trunc().max(0.0) };
        let (mut profit, mut loss, mut points) = (profit, loss, points);
        if !self.c.v6 { if !na(limit) { profit = N } if !na(stop) { loss = N } if !na(trail) { points = N } }
        let seq = match seq { Some(s) => s, None => self.next() };
        self.exits.push(Exit { seq, id, from, qty, pct: if na(pct) { 100.0 } else { pct }, limit, stop, profit, loss, trail, points, offset, wait, lots, off: false });
        // the state of a trailing stop goes on only when the same activation is placed again. Changed or new, it starts from the close of this bar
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

    // ── Fills ──
    fn fee(&self, q: f64, p: f64) -> f64 { match self.c.fee { Fee::Percent => q * p * self.c.point * self.c.fee_value / 100.0, Fee::Contract => q * self.c.fee_value, Fee::Order => self.c.fee_value } }
    /// Closes q, from the trade opened first (or only the trades of the chosen entry).
    fn reduce(&mut self, mut q: f64, p: f64, id: S, only: Option<u64>) {
        let whole = q;
        let mut k = 0;
        while !self.nil(q, whole) && k < self.open.len() {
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
            self.net += t.profit + share;      // the fee of entering was taken off on the day it opened
            self.gross[usize::from(t.profit < 0.0)] += t.profit.abs();
            self.count[if t.profit > 0.0 { 0 } else if t.profit < 0.0 { 1 } else { 2 }] += 1.0;
            self.closed.push(t);
            q = self.grid(q - part);
            if !self.nil(have - part, have) { self.open[k].qty = self.grid(have - part); self.open[k].fee -= share; k += 1 } else { self.open.remove(k); }
        }
        if !self.open.is_empty() { self.note(PART) }
    }
    /// Takes q off the shares of the entries, from the front.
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
        // when an earlier order has reversed the position since this close was placed, there is nothing to close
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
                // a market entry closes all of the opposite position there is at the fill and opens q. The others open only what they were placed for less what they closed
                let net = o.kind == Kind::Raw || o.add || !market;
                if !market { q = self.grid(q + o.flip) }
                let back = if !flip { 0.0 } else if net { q.min(pos.abs()) } else { pos.abs() };
                if net { q = self.grid(q - back) }
                if q > 0.0 && (market || !flip || o.kind == Kind::Raw) {
                    if market { self.now = old }
                    let room = self.room(o, pos, q, p);
                    self.now = p;
                    if !room {      // fine when placed but short of money at the fill price: refused as a whole — the opposite position stays too, and its exits rest until they are placed again
                        if flip && market {
                            self.orders.retain(|x| !(matches!(x.kind, Kind::Close { .. } | Kind::All) && x.dir == o.dir));
                            for e in &mut self.exits { e.off |= !e.lots.is_empty() }
                        }
                        self.now = old;
                        return;
                    }
                }
                if flip { self.reduce(back, p, o.id, None); if !self.nil(pos.abs() - back, pos) { self.spend(back, |_| true) } else { self.lots.clear() } }
                if o.kind == Kind::Raw || self.allow == 0.0 || self.allow == o.dir { self.begin(o, q, p); if let Some(b) = &mut self.batch { if o.kind == Kind::Entry && market { b.opened = o.dir } } }
            }
        }
        if o.oca_type > 0.0 && !o.oca.is_empty() && o.oca != NA_S {
            let (g, t, q) = (o.oca, o.oca_type, o.qty);
            if t == 1.0 { self.orders.retain(|x| x.oca != g) } else { for x in self.orders.iter_mut().filter(|x| x.oca == g) { x.qty -= q } self.orders.retain(|x| x.oca != g || x.qty > 0.0 || x.qty.is_nan()) }
        }
    }
    /// Can the position after the fill be carried on margin at this price. q = the amount newly opened.
    fn room(&self, o: &Order, pos: f64, q: f64, p: f64) -> bool {
        let m = self.margin_of(o.dir) * self.c.point;
        if m == 0.0 { return true }
        let over = |need: f64, equity: f64| need - equity > equity.abs() * 1e-11;
        let held = if pos * o.dir > 0.0 { pos.abs() } else { 0.0 };
        let equity = self.equity();
        // reversing what was opened on this very bar takes the margin of both sides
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
    /// What this exit closes of this entry. The share held by exits placed earlier is taken off.
    fn share(&self, e: u64, lot: u64) -> Option<f64> {
        let l = self.lots.iter().find(|l| l.seq == lot)?;
        let mut left = l.left;
        for x in self.exits.iter().filter(|x| x.lots.contains(&lot) && !l.done.contains(&(x.id, x.from))) {
            let want = if na(x.qty) { let q = self.floor(l.qty * x.pct / 100.0); if q == 0.0 { self.c.lot } else { q } } else { self.floor(x.qty) };
            let q = want.min(left);
            if x.seq == e { return (!self.nil(q, l.qty)).then_some(q) }
            left -= q;
        }
        None
    }
    fn tidy(&mut self) {
        let gone: Vec<u64> = self.lots.iter().filter(|l| self.nil(l.left, l.qty)).map(|l| l.seq).collect();
        self.lots.retain(|l| !gone.contains(&l.seq));
        if self.open.is_empty() { self.lots.clear() }
        let (lots, orders) = (&self.lots, &self.orders);
        self.exits.retain(|e| lots.iter().any(|l| e.lots.contains(&l.seq)) || e.wait.iter().any(|s| orders.iter().any(|o| o.seq == *s)));
        let flat = self.open.is_empty();
        self.orders.retain(|o| !(flat && matches!(o.kind, Kind::Close { .. } | Kind::All)));
    }
    /// The lines one exit puts on one entry: (limit, stop, price where the trailing stop comes on, trailing distance).
    fn lines(&self, e: &Exit, l: &Lot, d: f64) -> (f64, f64, f64, f64) {
        let t = self.c.tick;
        let near = |a: f64, b: f64, hi: bool| if na(a) { b } else if na(b) { a } else if hi == (d > 0.0) { a.max(b) } else { a.min(b) };
        let limit = near(e.limit, if na(e.profit) { N } else { l.price + d * e.profit * t }, false);
        let stop = near(e.stop, if na(e.loss) { N } else { l.price - d * e.loss * t }, true);
        let arm = near(e.trail, if na(e.points) { N } else { l.price + d * e.points * t }, false);
        (self.tick(limit, d > 0.0), self.tick(stop, d < 0.0), self.tick(arm, d > 0.0), e.offset * t)
    }
    /// Fills in turn the orders touched on the way from p to q (p = q: right there). at = lines already passed at this price fill at p.
    fn leg(&mut self, mut p: f64, q: f64) {
        for _ in 0..10_000 {
            let mut best: Option<(f64, f64, u64, Who, How)> = None;      // (distance, for a line already passed the distance to it, sequence, who, how)
            // d = side of the order, v = the line. A stop when price passes to that side, a limit when it passes to the other.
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
    /// When the margin is short, closes four times the missing amount right there.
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
    /// A new bar has ended — fills the orders waiting along the path of this bar. The script runs after that.
    pub fn on_bar(&mut self, b: Bar, bar: f64) {
        (self.b, self.bar, self.at) = (b, bar, At::Open);
        if self.open.is_empty() && self.orders.is_empty() { self.now = b.c; return }
        self.market(b.o);      // whether it can be carried is judged on the equity at the close of the bar before — the gain up to the open does not count yet
        (self.now, self.at) = (b.o, At::Line);
        self.leg(b.o, b.o);
        self.margin_call(b.o);
        let up = b.h - b.o < b.o - b.l;      // the extreme nearer to the open first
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
    /// After the script has run. With process_orders_on_close once more at the close.
    pub fn after(&mut self) {
        self.at = At::Close;
        // immediately = true fills after the script has run, at this bar's close — position_size on that bar is the value before the close
        for o in std::mem::take(&mut self.soon) { self.fill(&o, self.b.c + self.slip(o.dir)); self.tidy() }
        if self.c.on_close { let c = self.b.c; self.market(c); self.leg(c, c); self.now = c; }
    }
}
