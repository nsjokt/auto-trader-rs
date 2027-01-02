//! The paper engine of every strategy file (strategies/, M107.4b). One engine = one coin; the script decides, the size, the protection and the orders are the base's.
//! At each bar close the script is run over every stored bar and says what it holds after the next open. In only at the open where the script opens (missed, blocked or stale = not taken, no late entry),
//! out whenever the script is flat or on the other side. Between bar closes the script's stop and limit and the emergency stop are watched like every engine's.
use crate::plugins::{find, Plugin};
use crate::registry::{Add, Built, Feed, Judge, Replay, Screen, Strategy};
use crate::spec::{insts as spec_insts, put, share, Decl, Plan, Sec, World, PERP, SPOT, SPOT_FEE};
use crate::{account, dir_str, f, go_live, insts, lack, last_px, margin_status, missed, s, wallet, Again, Inst, Redo, NO_BOOK};
use at_core::guard::{Pos, Reason, Side};
use at_pine::play::{Seat, Span, Want};
use at_runtime::data::{read_funding, read_minutes, Candle, Minutes};
use at_runtime::orders::Order;
use at_runtime::perp::{funding_sum, PerpError};
use at_runtime::quotes::Quotes;
use at_runtime::replay::{iso_naive, parse_iso, Ctx, Driver, Engine, GuardTarget, Res, Series};
use at_runtime::risk::RestoredOpen;
use at_runtime::store::BarStore;
use serde_json::{json, Value};
use std::path::Path;

/// Every stored bar: the script starts at the store's first one, in a replay and live alike.
const ALL: i64 = 1_000_000;
/// The newest bars that must be there without a gap (live tells when they are not).
const RECENT: i64 = 100;
/// Emergency stop and share of the engine's capital when the section names none — the same defaults as `directional`.
pub const EMERGENCY: f64 = 0.20;
const SHARE: f64 = 1.0;

/// stop·take = the script's own prices for the whole position, as of the last bar close.
struct Position { pid: String, dir: Side, entry_us: i64, opened_us: i64, entry: f64, qty: f64, fee: f64, size_usd: f64, wallet_pid: String, stop: Option<f64>, take: Option<f64> }
#[derive(Clone)]
struct Entry { dir: Side, size: f64, stop: Option<f64>, take: Option<f64> }

pub struct General { name: String, id: String, bar_s: i64, tf: String, coin: String, inst: Inst, sector: String, perp: bool, max_pct: f64, /** None = the emergency stop is switched off */ sl_pct: Option<f64>, deploy_frac: f64, multiplier: f64,
                     /// Err = why there is no script: nothing is opened, what is held is closed at the next bar close.
                     seat: Result<Seat, String>, last_bar: Option<i64>, pos: Option<Position>, again: Redo<Entry>,
                     /// A rehearsal: the entry counts at the market price, as the script's own does — the wallet's price impact would move every stop that is counted from it.
                     plain: bool }

fn dir_no(d: Side) -> i8 { if d == Side::Long { 1 } else { -1 } }
/// (stop, take) of a script's answer; NaN = none.
fn prices(w: &Want) -> (Option<f64>, Option<f64>) { (Some(w.stop).filter(|x| x.is_finite()), Some(w.limit).filter(|x| x.is_finite())) }

impl General {
    /// file = the strategy file of this build the spec was made for (None = taken out or refused since).
    pub fn new(v: &Value, file: Option<&Plugin>) -> Res<Self> {
        let (coin, tf) = (s(v, "coin")?, s(v, "interval")?);
        let inst = insts(v)?.remove(&coin).ok_or("spec has no insts")?;
        let n = |k: &str| f(v, k).and_then(|x| if x > 0.0 { Ok(x) } else { Err(format!("spec {k} must be above 0")) });
        let sl_pct = n("catastrophic_sl_pct")?;
        if sl_pct >= 1.0 { return Err("spec catastrophic_sl_pct must be below 1".into()) }
        let on = v.get("emergency_stop").map_or(Some(true), Value::as_bool).ok_or("spec emergency_stop is not true or false")?;      // off only when the spec says so
        let seat = match file {
            None => Err(format!("{} of strategies/ is not in this build", v["plugin"]["file"].as_str().unwrap_or("the file"))),
            Some(p) if !p.paper.is_empty() => Err(format!("strategies/{}: not tradable on paper — {}", p.file, p.paper.join(" · "))),
            Some(p) if p.market != inst.market || p.interval != tf => Err(format!("the market or interval of strategies/{} changed to {} {} (this engine is {} {tf})", p.file, p.market, p.interval, inst.market)),
            Some(p) => p.seat().ok_or_else(|| format!("strategies/{}: rejected file", p.file)),
        };
        Ok(General { name: s(v, "name")?, id: s(v, "strategy")?, bar_s: v["bar_seconds"].as_i64().filter(|x| *x > 0).ok_or("bar_seconds")?, tf, coin, perp: inst.market == "perp", inst, sector: s(v, "sector")?, max_pct: n("max_position_pct")?, sl_pct: on.then_some(sl_pct),
                     deploy_frac: f(v, "deploy_frac")?, multiplier: f(v, "multiplier")?, seat, last_bar: None, pos: None, again: Redo::new(), plain: false })
    }
    fn state(&self, p: &Position) -> Value {
        json!({"position_id": p.pid, "coin": self.coin, "side": dir_str(p.dir), "entry_time": iso_naive(p.entry_us), "entry_price": p.entry, "quantity": p.qty, "entry_fee_usd": p.fee, "futures_position_id": p.wallet_pid,
               "sl_price": self.line(p).map(|l| l.0), "tp_price": p.take, "script_stop": p.stop})
    }
    /// The nearer of the emergency stop and the script's own: (price, is it the script's). None = neither.
    fn line(&self, p: &Position) -> Option<(f64, bool)> {
        let far = self.sl_pct.map(|s| p.entry * if p.dir == Side::Long { 1.0 - s } else { 1.0 + s });
        match (p.stop, far) { (Some(x), Some(far)) if (p.dir == Side::Long) != (x > far) => Some((far, false)), (Some(x), _) => Some((x, true)), (None, far) => far.map(|x| (x, false)) }
    }
    fn open(&mut self, cx: &mut Ctx, e: Entry) -> Res<()> {
        let (i, us) = (self.inst.clone(), cx.clock.us());
        let book = if self.perp { cx.order_book(&i.id, &i.symbol) } else { Some(cx.book(&i.id, &i.symbol)) };
        let Some((bids, asks)) = book else { return Ok(()) };      // this program no longer holds the seat
        if bids.is_empty() || asks.is_empty() || !(asks[0].price > 0.0 && bids[0].price > 0.0) { missed(cx, &self.name, &self.coin, NO_BOOK); return Ok(()) }
        let pid = format!("{}_{}_{us:x}", self.id, self.coin);
        let wallet_pid = if self.perp { format!("paper_{}_{us:x}_{}", dir_str(e.dir), self.coin) } else { String::new() };
        let mut size = e.size;
        if self.perp {
            size = size.min(cx.perp(&self.name)?.usdt() * 0.995);      // 0.5% = room for the fee
            if size < 0.5 * e.size { missed(cx, &self.name, &self.coin, "not enough free margin"); return Ok(()) }
        }
        let last = if self.perp { last_px(cx, &i) } else { 0.0 };
        let o = Order { engine: &self.name, pid: &pid, inst: &i.id, symbol: &i.symbol, buy: e.dir == Side::Long, why: "open", want: size, unit: "quote" };
        let sent = if self.perp { cx.send(o, |cx| Ok(cx.perp(&self.name)?.open(&wallet_pid, &i.symbol, e.dir, size, (&bids, &asks), last, us)))?.map(|r| r.map(|x| (x.price, x.qty, x.fee, x.qty * x.price)).map_err(|e| format!("{e:?}"))) }
            else { cx.send(o, |cx| Ok(cx.spot(&self.name).market_buy(&i.symbol, size, &bids, &asks, us)))?.map(|r| r.map(|x| (x.avg_price, x.filled, x.fee, size)).map_err(|e| format!("{e:?}"))) };
        let Some(r) = sent else { self.again.add(&pid, Again::Open(e)); return Ok(()) };
        let (entry, qty, fee, size_usd) = match r { Ok(x) => x, Err(e) => { missed(cx, &self.name, &self.coin, &format!("the fill did not work {e}")); return Ok(()) } };
        let entry = if self.plain { asks[0].price } else { entry };
        // the script counts its prices from its own entry: now that is known. When it would not hold at this price at all, the prices seen from the close close it
        let at = match &self.seat { Ok(x) => x.want(entry), Err(why) => Err(why.clone()) };
        let (stop, take) = match &at { Ok(w) if w.side == dir_no(e.dir) => prices(w), _ => (e.stop, e.take) };
        let p = Position { pid, dir: e.dir, entry_us: us, opened_us: us, entry, qty, fee, size_usd, wallet_pid, stop, take };
        let (pid, state) = (p.pid.clone(), self.state(&p));
        self.pos = Some(p);
        cx.register_open(&pid, &self.name, &self.coin, size_usd, &self.sector, &state)?;
        at.map(|_| ())      // told after the holding is in the ledger
    }
    fn close(&mut self, cx: &mut Ctx, reason: &str) -> Res<()> {
        let Some(p) = &self.pos else { return Ok(()) };
        let (i, us) = (self.inst.clone(), cx.clock.us());
        let fund = if self.perp { cx.funding_try(&i.id, &i.symbol, p.entry_us.div_euclid(1000), us.div_euclid(1000)) } else { Ok(vec![]) };
        let last = if self.perp { last_px(cx, &i) } else { 0.0 };
        let book = if self.perp { cx.order_book(&i.id, &i.symbol) } else { Some(cx.book(&i.id, &i.symbol)).filter(|b| !b.0.is_empty()) };      // a perp wallet fills at the last price when the book is empty, a spot one needs a buyer
        let Some((bids, asks)) = book else { self.again.later(cx, &p.pid, reason.into()); return Ok(()) };
        let o = Order { engine: &self.name, pid: &p.pid, inst: &i.id, symbol: &i.symbol, buy: p.dir == Side::Short, why: "close", want: p.qty, unit: "base" };
        // (price, fee, funding counted until, fee the wallet did not have)
        let sent = if self.perp { cx.send(o, |cx| Ok(cx.perp(&self.name)?.close(&p.wallet_pid, (&bids, &asks), last, fund.as_deref().unwrap_or(&[]), us)))?.map(|r| match r {
                Err(PerpError::NotFound) => Err(Err(format!("{}: held in the ledger but not in the futures wallet — a person has to check", p.pid))),
                r => r.map(|x| (x.price, x.fee, x.until_us, x.waived)).map_err(|e| Ok(format!("{e:?}"))),
            }) }
            else { cx.send(o, |cx| Ok(cx.spot(&self.name).market_sell(&i.symbol, p.qty, &bids, &asks, us)))?.map(|r| r.map(|x| (if x.avg_price > 0.0 { x.avg_price } else { p.entry }, x.fee, us, 0.0)).map_err(|e| Ok(format!("{e:?}")))) };
        let Some(r) = sent else { self.again.add(&p.pid, Again::Close(reason.into())); return Ok(()) };
        let (exit, fee, until_us, waived) = match r {
            Ok(x) => x,
            Err(Err(e)) => return Err(e),
            Err(Ok(e)) => { eprintln!("{}: closing failed {e} — again", self.name); self.again.later(cx, &p.pid, reason.into()); return Ok(()) }
        };
        cx.funding_lost(&self.name, &i.symbol, &fund);
        let Some(p) = self.pos.take() else { return Ok(()) };      // held above
        let gross = if p.dir == Side::Long { exit - p.entry } else { p.entry - exit } * p.qty;
        let funding = funding_sum(&fund.unwrap_or_default(), p.entry * p.qty, p.dir, p.entry_us.div_euclid(1000), until_us.div_euclid(1000));
        let pnl = gross - p.fee - fee + funding + waived;
        let meta = json!({"coin": self.coin, "entry_fee_usd": p.fee, "entry_price": p.entry, "entry_state": self.state(&p), "exit_fee_usd": fee, "exit_price": exit, "funding_usd": funding, "gross_usd": gross, "reason": reason, "side": dir_str(p.dir)});
        cx.record_close(&self.name, &p.pid, pnl, json!({"engine": self.name, "symbol": self.coin, "trade_type": "directional", "opened_at": iso_naive(p.opened_us), "closed_at": iso_naive(us), "size_usd": p.size_usd,
                                                       "pnl_usd": pnl, "quantity": p.qty, "instrument_id": i.id, "asset_class": i.asset_class, "venue": i.venue, "currency": i.currency, "metadata": meta}))
    }
    /// The script opens here: take it now or not at all.
    fn enter(&mut self, cx: &mut Ctx, dir: Side, stop: Option<f64>, take: Option<f64>) -> Res<()> {
        if cx.entry_block.is_some() { return Ok(()) }      // the loop says why
        if cx.stale { cx.tell(format!("{}: {} entry signal of a bar that closed before the restart — not entered", self.name, self.coin)); return Ok(()) }
        let size = cx.risk.engine_capital(&self.name) * self.deploy_frac * self.multiplier * self.max_pct.min(0.5);
        if !(size > 0.0) { missed(cx, &self.name, &self.coin, "no capital left"); return Ok(()) }
        let Some(lease) = cx.allow(&self.name, &self.coin, size)? else { return Ok(()) };
        let r = self.open(cx, Entry { dir, size, stop, take });
        cx.end_reservation(lease);
        r
    }
}

impl Engine for General {
    fn name(&self) -> &str { &self.name }
    fn bar_seconds(&self) -> i64 { self.bar_s }
    fn on_bar_close(&mut self, cx: &mut Ctx) -> Res<()> {
        let seat = match &mut self.seat {
            Ok(x) => x,
            Err(why) => {
                if self.pos.is_none() { return Ok(()) }
                cx.tell(format!("{}: {why} — closing the {} it holds", self.name, self.coin));
                return self.close(cx, "script_gone")
            }
        };
        let step = self.bar_s * 1000;
        let mut c = cx.candles(&self.inst.id, &self.tf, ALL)?;
        if c.last().is_some_and(|l| (l.t_ms + step) * 1000 > cx.clock.us()) { c.pop(); }
        let n = c.first().zip(c.last()).map_or(1, |(a, b)| ((b.t_ms - a.t_ms) / step + 1).min(RECENT));
        lack(cx, &self.name, &[(&self.inst, &self.tf, n)])?;
        let Some((last, px)) = c.last().map(|l| (l.t_ms, l.close)) else { return Ok(()) };
        if self.last_bar == Some(last) { return Ok(()) }      // this close has been judged
        let bars: Vec<at_pine::Bar> = c.iter().map(|b| at_pine::Bar { t: b.t_ms as f64, o: b.open, h: b.high, l: b.low, c: b.close, v: b.volume }).collect();
        // its prices are counted from this close: the next open is not known yet, and a replay and live must get the same answer
        let w = seat.see(&bars).and_then(|_| seat.want(px)).map_err(|e| format!("the script stopped: {e}"))?;
        self.last_bar = Some(last);
        let (stop, take) = prices(&w);
        cx.saw(&self.coin, if w.side < 0 && !self.perp { "the script is short — on spot this stays flat" } else { "direction of the script" }, w.side as f64, 0.0, if self.perp { w.side } else { w.side.max(0) });
        let want = match w.side { 1 => Some(Side::Long), -1 if self.perp => Some(Side::Short), _ => None };
        if self.pos.as_ref().is_some_and(|p| Some(p.dir) != want) {
            self.close(cx, "signal")?;
            if self.pos.is_some() { if want.is_some() && w.opened { missed(cx, &self.name, &self.coin, "the previous holding is not closed yet") } return Ok(()) }
        }
        let Some(mut p) = self.pos.take() else { return match want { Some(dir) if w.opened => self.enter(cx, dir, stop, take), _ => Ok(()) } };
        let moved = (p.stop, p.take) != (stop, take);
        (p.stop, p.take) = (stop, take);
        let (pid, state) = (p.pid.clone(), self.state(&p));
        self.pos = Some(p);
        if moved { cx.save_all(&self.name, &[], Some((&pid, &state))) } else { Ok(()) }
    }
    fn series(&self) -> Vec<Series> {
        let i = &self.inst;
        vec![Series { id: i.id.clone(), venue: i.venue.clone(), market: i.market.clone(), base: i.base.clone(), tf: self.tf.clone() }]
    }
    fn redo(&mut self, cx: &mut Ctx) -> Res<()> {
        for (pid, a) in self.again.list(cx) { match a { Again::Open(e) => self.open(cx, e)?, Again::Close(r) => if self.open_ids().contains(&pid) { self.close(cx, &r)? } } }
        Ok(())
    }
    fn guard_targets(&self) -> Vec<GuardTarget> {
        self.pos.iter().map(|p| GuardTarget { pid: p.pid.clone(), inst_id: self.inst.id.clone(), symbol: self.inst.symbol.clone(),
            pos: Pos { side: p.dir, entry: p.entry, stop: self.line(p).map(|l| l.0), take_profit: p.take, liq_price: None, trail_pct: None, trail_peak: None, entered_at: None, leverage: 1.0 } }).collect()
    }
    fn guard_close(&mut self, cx: &mut Ctx, _: &str, reason: Reason) -> Res<()> {
        let own = self.pos.as_ref().is_some_and(|p| self.line(p).is_some_and(|l| l.1));
        match reason { Reason::Stop => self.close(cx, if own { "stop" } else { "catastrophic_sl" }), Reason::TakeProfit => self.close(cx, "take_profit"), o => Err(format!("not a watch reason of {}: {o:?}", self.id)) }
    }
    fn margin(&mut self, cx: &mut Ctx) -> Res<Option<Value>> {
        if !self.perp { return Ok(None) }
        let held: Vec<(String, Inst)> = self.pos.iter().map(|p| (p.wallet_pid.clone(), self.inst.clone())).collect();
        let v = margin_status(cx, &self.name, &held)?;
        let gone = cx.perp(&self.name)?.liquidated_ids();      // not only this minute's: one saved just before a restart must be closed in the ledger too
        if self.pos.as_ref().is_some_and(|p| gone.contains(&p.wallet_pid)) { self.close(cx, "liquidated")? }
        Ok(Some(v))
    }
    fn open_ids(&self) -> Vec<String> { self.pos.iter().map(|p| p.pid.clone()).collect() }
    fn restore(&mut self, rows: &[RestoredOpen]) -> Res<()> {
        for o in rows {
            let v: Value = serde_json::from_str(o.state.as_deref().ok_or_else(|| format!("{}: no engine_state", o.pid))?).map_err(|e| format!("{}: {e}", o.pid))?;
            let dir = match v["side"].as_str() { Some("long") => Side::Long, Some("short") if self.perp => Side::Short, x => return Err(format!("{}: direction {x:?}", o.pid)) };
            if self.pos.is_some() || s(&v, "coin")? != self.coin { return Err(format!("{}: a holding this engine cannot handle", o.pid)) }
            let price = |k: &str| match &v[k] { Value::Null => Ok(None), x => x.as_f64().map(Some).ok_or_else(|| format!("{}: {k} is not a number ({x})", o.pid)) };
            self.pos = Some(Position { pid: o.pid.clone(), dir, entry_us: parse_iso(&s(&v, "entry_time")?)?, opened_us: parse_iso(&o.opened_at)?, entry: f(&v, "entry_price")?, qty: f(&v, "quantity")?,
                                       fee: f(&v, "entry_fee_usd")?, size_usd: o.size_usd, wallet_pid: s(&v, "futures_position_id")?, stop: price("script_stop")?, take: price("tp_price")? });
        }
        Ok(())
    }
    fn open_rows(&self) -> Vec<Value> { self.pos.iter().map(|p| json!({"engine": self.name, "symbol": self.coin, "opened_at": iso_naive(p.opened_us), "size_usd": p.size_usd})).collect() }
}

/// Replay: prices from the store's own bars, the watch on 1-minute bars, funding from the settled history.
fn build_replay(specs: &[Value], data: &Path) -> Built {
    let first = &specs[0];
    let mut cx = account(first, &s(first, "name")?)?;
    (cx.half_spread, cx.depth_usd) = (f(first, "half_spread")?, f(first, "depth_usd")?);
    let mut out: Vec<Box<dyn Engine>> = vec![];
    for v in specs {
        let e = General::new(v, find(&s(v, "strategy")?))?;
        if let Err(why) = &e.seat { return Err(why.clone()) }      // nothing to replay
        wallets(v, &e, &mut cx)?;
        let (i, y) = (&e.inst, &e.inst.symbol);
        let st = BarStore::open(&data.join("market_snapshot/market"), &i.venue, &i.market, &i.base, &e.tf)?;
        prepare(&mut cx, &e, st);
        if e.perp {
            let d = data.join("futures");
            cx.funding.insert(y.clone(), read_funding(&d.join("none"), &d.join(format!("{y}_funding_full.parquet")))?);
            cx.minute_files.insert(y.clone(), ["m73", "lev1m"].iter().map(|x| data.join(format!("{x}/k1m_{y}.parquet"))).collect());
        } else { cx.minutes.insert(y.clone(), read_minutes(&[data.join(format!("spot1m/k1m_{y}.parquet"))])?); }
        out.push(Box::new(e));
    }
    Ok((out, cx))
}
fn prepare(cx: &mut Ctx, e: &General, st: BarStore) {
    let path: Vec<Candle> = st.after(i64::MIN, i64::MAX).iter().map(|b| Candle { t: b.t_ms as f64 / 1e3, open: b.open, high: b.high, low: b.low, close: b.close, volume: b.volume }).collect();
    cx.market.add_bars_path(&e.inst.symbol, e.bar_s, &path, 24);
    cx.stores.insert((e.inst.id.clone(), e.tf.clone()), st);
}
/// One holding of the engine by bars, the way `Seat::spans` counts them; why = the reason it was closed for ("" = still held).
#[derive(Clone, Debug, PartialEq)]
pub struct Held { pub side: i8, pub from: usize, pub to: Option<usize>, pub why: String }
/// The engine's own replay over these bars with nothing in its way (no cost, no limit, a book that is always there), next to what the script holds: (engine, script). stop = the emergency stop, None = switched off.
/// The minutes inside a bar go the way the script's own fills assume: open, the nearer extreme, the other one, close. Err = the script asks for what the engine cannot do.
pub fn rehearse(x: &Plugin, stop: Option<f64>, bars: &[at_pine::Bar]) -> Res<(Vec<Held>, Vec<Span>)> {
    let ((step, y), Some(first)) = ((at_runtime::store::tf_ms(x.interval)?, "COINUSDT"), bars.first()) else { return Err("no bars".into()) };
    let mut seat = x.seat().ok_or("rejected file")?;
    seat.see(bars)?;
    seat.fit()?;
    let free = json!({"qty_step": 0.0, "qty_digits": null, "min_cost": 0.0, "min_base": 0.0, "fee": 0.0, "tiers": [], "tier_by_qty": false, "liq_fee": 0.0});
    // a small share: with `plain` the wallet pays a little more than the ledger counts, and after some 1,700 trades with half of everything it could not pay for the next one
    let v = json!({"strategy": x.name, "name": x.name, "coin": "COIN", "interval": x.interval, "bar_seconds": step / 1000, "sector": "", "insts": spec_insts("binance", x.market, [&"COIN".to_string()]), "max_position_pct": SHARE, "catastrophic_sl_pct": stop.unwrap_or(EMERGENCY), "emergency_stop": stop.is_some(),
                   "deploy_frac": 1e-3, "multiplier": 1.0, "seed_usd": 1e6, "initial_capital": 1e6, "wallet": {"USDT": 1e6}, "wallet_key": "", "spot_fee": 0.0, "latency_mean_bps": 0.0, "latency_jitter_bps": 0.0, "perp": free, "perps": {},
                   "limits": {"max_orders_per_minute": 1000, "max_notional_per_coin_usd": 1e300, "max_positions_per_strategy": 1}});
    let e = General { plain: true, ..General::new(&v, Some(x))? };
    let mut cx = account(&v, &e.name)?;
    cx.depth_usd = 1e300;
    wallets(&v, &e, &mut cx)?;
    let col = |f: fn(&at_pine::Bar) -> f64| bars.iter().map(f).collect::<Vec<f64>>();
    let t: Vec<i64> = bars.iter().map(|b| b.t as i64).collect();
    // where bars are missing an order fills when the market comes back, as the script's does (this path is laid first, so `prepare` keeps it)
    let mut path: Vec<Candle> = vec![];
    for (i, b) in bars.iter().enumerate() {
        path.push(Candle { t: b.t / 1e3, open: b.o, high: b.h, low: b.l, close: b.c, volume: b.v });
        if let Some(n) = bars.get(i + 1).filter(|n| n.t as i64 > t[i] + step) { path.push(Candle { t: b.t / 1e3 + step as f64 / 1e3, open: n.o, high: n.o, low: n.o, close: n.o, volume: 0.0 }) }
    }
    cx.market.add_bars_path(y, step / 1000, &path, 24);
    prepare(&mut cx, &e, BarStore::from_rows(step, &t, &t.iter().map(|t| t + step).collect::<Vec<_>>(), [&col(|b| b.o), &col(|b| b.h), &col(|b| b.l), &col(|b| b.c), &col(|b| b.v)])?);
    let mut m = Minutes::default();
    let mut put = |t: i64, a: f64, b: f64| { m.t.push(t as f64 / 1e3); m.o.push(a); m.h.push(a.max(b)); m.l.push(a.min(b)); m.c.push(b) };
    for (i, b) in bars.iter().enumerate() {
        let near = b.h - b.o < b.o - b.l || b.h - b.o == b.o - b.l && b.c < b.o;
        let (p, q) = if near { (b.h, b.l) } else { (b.l, b.h) };
        for (at, from, to) in [(0, b.o, b.o), (60_000, b.o, p), (120_000, p, q), (step - 60_000, q, b.c)] { put(t[i] + at, from, to) }
        if let Some(n) = bars.get(i + 1).filter(|n| n.t as i64 > t[i] + step) { put(t[i] + step, n.o, n.o) }
    }
    cx.minutes.insert(y.into(), m);
    let mut l: Vec<Box<dyn Engine>> = vec![Box::new(e)];
    let end = (t[t.len() - 1] + step) as f64 / 1e3;
    Driver::new(crate::spec::CLOSE_DELAY).run(&mut l, &mut cx, first.t / 1e3, end)?;
    let bar = |s: &Value| -> Res<usize> { let ms = parse_iso(s.as_str().ok_or("no time")?)? / 1000; Ok(t.partition_point(|x| x + step <= ms)) };
    let mut out = vec![];
    for r in &cx.trades { out.push(Held { side: if r["metadata"]["side"] == "long" { 1 } else { -1 }, from: bar(&r["opened_at"])?, to: Some(bar(&r["closed_at"])?), why: r["metadata"]["reason"].as_str().unwrap_or("?").into() }) }
    for (r, g) in l[0].open_rows().iter().zip(l[0].guard_targets()) { out.push(Held { side: dir_no(g.pos.side), from: bar(&r["opened_at"])?, to: None, why: String::new() }) }
    Ok((out, seat.spans()))
}
/// This engine's own wallet and ledger share.
fn wallets(v: &Value, e: &General, cx: &mut Ctx) -> Res<()> {
    cx.risk.set_engine_ledger(&e.name, f(v, "seed_usd")?);
    if e.perp { cx.perps.insert(e.name.clone(), wallet(v)?); } else { cx.spots.insert(e.name.clone(), (account(v, &e.name)?.wallet, s(v, "wallet_key")?)); }
    Ok(())
}
pub fn build_live(v: &Value, store: &Path, md: &str, db: &Path) -> Res<(Box<dyn Engine>, Ctx)> {
    let e = General::new(v, find(&s(v, "strategy")?))?;
    if let Err(why) = &e.seat { eprintln!("{}: {why} — no new entries, what is held is closed at the next bar close", e.name) }
    let mut cx = account(v, &e.name)?;
    wallets(v, &e, &mut cx)?;
    go_live(v, &mut cx, db, Some(Quotes::new(md)), Some(store.into()))?;
    Ok((Box::new(e), cx))
}

/// The registration of a file: what the header fixes and the general engine.
pub fn record(p: &'static Plugin) -> Strategy {
    let perp = p.market == "perp";
    let list = |x: Vec<&'static str>| -> &'static [&'static str] { Box::leak(x.into_boxed_slice()) };      // made once, for the life of the program
    let text = if perp { "A strategy put in as a file: its script decides at each bar close, long or short on a perpetual, without leverage. A stop always watches the price in between." }
        else { "A strategy put in as a file: its script decides at each bar close when to buy the coin and when to sell it. A stop always watches the price in between." };
    Strategy {
        decl: Decl { id: p.name, label: p.name, legs: if perp { PERP } else { SPOT } },
        about: Box::leak(Box::new([("en", p.what, text, "")])), terms: &[], labels: &[], prefix: Box::leak(format!("{}_binance_", p.name).into_boxed_str()),
        base: None, coins: "coins", per_coin: true, plans: Some(plans), spec,
        live: Some(build_live), replay: Some(Replay { group: p.name, many: true, build: build_replay }), place: None, first_wallet: None,
        feed: Some(if perp { Feed::Perp } else { Feed::Spot { hourly: false } }), since: &[], continuous: false, judge: Judge::Closes(20), sizes: &["max_position_pct"],
        screen: Some(Screen { preset: "clean", interval: p.interval, venue: "binance", coins: list(vec![p.name, "coins"]) }), daily: None,
    }
}
fn plans(id: &str, s: &Sec, sw: &Sec, add: &mut Add) -> Res<()> {
    let tf = find(id).ok_or_else(|| format!("config {id}: not a usable strategy file"))?.interval;
    for c in s.list("coins", &[])? { add("binance", &c, tf.into(), share(sw, &format!("{id}_{}", c.to_lowercase()))?, "", s.clone()) }
    Ok(())
}
/// What a section may say; the rest is in the file (or misspelt).
const KEYS: &[&str] = &["enabled", "exchange", "coins", "market", "interval", "leverage", "max_position_pct", "emergency_stop", "catastrophic_sl_pct", "drain_only", "start_date", "end_date"];
fn spec(w: &World, p: &Plan) -> Res<Value> { spec_of(w, p, find(p.decl.id).ok_or_else(|| format!("config {}: not a usable strategy file", p.decl.id))?) }
fn spec_of(w: &World, p: &Plan, x: &Plugin) -> Res<Value> {
    let s = &p.sec;
    if let Some(k) = s.m.keys().find(|k| !KEYS.contains(&k.as_str())) { return Err(s.bad(k, &format!("the section of a strategy file takes only {} — the script's inputs are edited in the file", KEYS.join(" · ")))) }
    for (k, v) in [("exchange", "binance"), ("market", x.market), ("interval", x.interval)] { if s.m.get(k).is_some_and(|y| y != v) { return Err(s.bad(k, &format!("only {v} — the header of strategies/{} decides it", x.file))) } }
    s.only(&[("leverage", json!(1))])?;
    if !x.paper.is_empty() { return Err(format!("strategies/{}: not tradable on paper — {}", x.file, x.paper.join(" · "))) }
    let (share, stop) = (s.f("max_position_pct", SHARE)?, s.f("catastrophic_sl_pct", EMERGENCY)?);
    if !(share > 0.0 && share <= 1.0) { return Err(s.bad("max_position_pct", "must be above 0 and at most 1")) }
    if !(stop > 0.0 && stop < 1.0) { return Err(s.bad("catastrophic_sl_pct", "must be above 0 and below 1 — to switch it off write emergency_stop: false")) }
    let purse = if x.market == "perp" { "futures" } else { "binance" };
    if w.cfg["isolation"]["sleeves"].get(p.decl.id).is_none() { return Err(format!("config isolation.sleeves.{} is missing — to use all of the capital: {{deploy_frac: 1, wallets: {{{purse}: {{asset: USDT, seed: 1}}}}}}", p.decl.id)) }
    let mut m = if x.market == "perp" { w.common(p, (purse, "paper_futures_binance"), 0.0)? } else { w.common(p, (purse, "paper_spot_binance"), SPOT_FEE)? };
    put(&mut m, json!({"coin": p.coin, "sector": "satellite", "insts": spec_insts("binance", x.market, [&p.coin]), "max_position_pct": share, "catastrophic_sl_pct": stop, "emergency_stop": s.b("emergency_stop", true)?, "plugin": {"file": x.file, "hash": x.hash}}));
    if x.market == "perp" { w.perps(m, std::slice::from_ref(&p.coin)) } else { Ok(m.into()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::Place;
    /// No file of this folder is a perpetual, so its spec is made from a hand-written record.
    #[test]
    fn a_perpetual_file_gets_its_own_futures_wallet_and_order_rules() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut cfg = at_runtime::yaml::config(&root.join("config.yaml")).unwrap();
        let st: &'static Strategy = Box::leak(Box::new(record(Box::leak(Box::new(file("perp", &[]))))));
        assert_eq!((st.decl.id, st.decl.legs.len(), st.feed == Some(Feed::Perp), st.prefix, st.sizes), ("hand", 1, true, "hand_binance_", &["max_position_pct"][..]));
        cfg["risk"]["initial_capital_usd"] = json!(1000.0);
        let place = Place::Replay { fx: 0.0, events: vec![] };
        let data = std::env::temp_dir().join(format!("at_plugin_spec_{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("maint_tiers.json"), r#"{"binance": {"COINUSDT": [[0.0, 50000.0, 0.01, 0.0]]}}"#).unwrap();
        cfg["isolation"]["sleeves"]["hand"] = json!({"deploy_frac": 1, "wallets": {"futures": {"asset": "USDT", "seed": 1}}});
        let w = World { cfg: &cfg, data: &data, place: &place, now_us: 0 };
        let p = |sec: Value| Plan { decl: &st.decl, st, name: "hand_binance_coin_1h".into(), exchange: "binance".into(), coin: "COIN".into(), interval: "1h".into(), weight: 0.1, sec: Sec::of("hand", &sec).unwrap() };
        let v = spec_of(&w, &p(json!({"coins": ["COIN"]})), &file("perp", &[])).unwrap();
        assert_eq!((&v["insts"]["COIN"]["market"], &v["wallet_key"], v["perp"].is_object()), (&json!("perp"), &json!("paper_futures_binance:hand_binance_coin_1h"), true), "{v}");
        assert!(General::new(&v, Some(&file("perp", &[]))).unwrap().perp);
        let e = spec_of(&w, &p(json!({"coins": ["COIN"]})), &file("perp", &["it adds to a holding"])).unwrap_err();
        assert!(e.contains("not tradable on paper") && e.contains("it adds to a holding"), "{e}");
        std::fs::remove_dir_all(data).unwrap();
    }
    fn file(market: &'static str, paper: &'static [&'static str]) -> Plugin { Plugin { file: "x.pine", name: "hand", what: "", market, interval: "1h", long: "", short: "", exit: "", hold: 0, strategy: true, line: 1, hash: "aa", why: &[], paper, make: None } }
}
