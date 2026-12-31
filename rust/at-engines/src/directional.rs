//! directional — port of the Python engines/directional.py (decisions, sizing) + the shared entry and exit of engines/base.py.
//! Decisions as in the original: close of a finished bar > SMA → hold spot, < SMA → close, disaster stop 20% below the entry (ticks).
use crate::{lack, missed, Again, Redo, NO_BOOK};
use at_runtime::orders::Order;
use crate::{account, f, go_live, insts, s, Inst};
use at_core::guard::{Pos, Reason, Side};
use at_runtime::data::{read_candles, read_minutes};
use at_runtime::ledger::Ledger;
use at_runtime::quotes::Quotes;
use at_runtime::replay::{iso_naive, parse_iso, Ctx, Engine, GuardTarget, Res, Series};
use at_runtime::risk::RestoredOpen;
use at_runtime::store::BarStore;
use serde_json::{json, Value};
use std::path::Path;

struct Position { pid: String, entry_us: i64, opened_us: i64, entry: f64, qty: f64, fee: f64, size_usd: f64, sma_period: i64 }

impl Position {
    /// engine_state of the ledger — same keys as active_positions[pid] in Python.
    fn state(&self, coin: &str) -> Value {
        json!({"coin": coin, "entry_fee_usd": self.fee, "entry_price": self.entry, "entry_time": iso_naive(self.entry_us), "futures_position_id": "", "position_id": self.pid,
               "quantity": self.qty, "side": "long", "sma_period": self.sma_period})
    }
}

pub struct Directional { name: String, bar_s: i64, tf: String, coin: String, inst: Inst, sector: String, sma: usize, max_pct: f64, sl_pct: f64, deploy_frac: f64, multiplier: f64, last_bar: Option<i64>, out_us: i64, pos: Option<Position>, again: Redo<f64> }

/// _sma_at_completed: takes finished bars only, gives (last close, mean of the last n). None when there are too few.
pub fn sma_at(done: &[f64], n: usize) -> Option<(f64, f64)> {
    if n == 0 || done.len() < n { return None }
    Some((done[done.len() - 1], done[done.len() - n..].iter().sum::<f64>() / n as f64))
}

impl Directional {
    pub fn from_spec(v: &Value) -> Res<Self> {
        if v["strategy"] != "directional" { return Err("not a directional spec".into()) }
        let coin = s(v, "coin")?;
        Ok(Directional { name: s(v, "name")?, bar_s: v["bar_seconds"].as_i64().ok_or("bar_seconds")?, tf: s(v, "interval")?, inst: insts(v)?.remove(&coin).ok_or("spec has no insts")?, coin, sector: s(v, "sector")?,
                         sma: v["sma_period"].as_u64().ok_or("sma_period")? as usize, max_pct: f(v, "max_position_pct")?, sl_pct: f(v, "catastrophic_sl_pct")?,
                         deploy_frac: f(v, "deploy_frac")?, multiplier: f(v, "multiplier")?, last_bar: None, out_us: i64::MIN, pos: None, again: Redo::new() })
    }

    /// The bars (finished ones, start of the last, last close). None when the history is short.
    fn bars(&self, cx: &Ctx) -> Res<Option<(Vec<f64>, i64, f64)>> {
        let c = cx.candles(&self.inst.id, &self.tf, (self.sma as i64 + 5).max(150))?;
        if c.len() < self.sma + 2 { return Ok(None) }
        let l = c[c.len() - 1];
        let done = if (l.t_ms + self.bar_s * 1000) * 1000 > cx.clock.us() { &c[..c.len() - 1] } else { &c[..] };
        Ok(Some((done.iter().map(|b| b.close).collect(), l.t_ms, l.close)))
    }

    fn saw(&self, cx: &Ctx, close: f64, sma: f64) { cx.saw(&self.coin, &format!("close above its {}-bar average", self.sma), close, sma, (close > sma) as i8) }
    fn enter(&mut self, cx: &mut Ctx) -> Res<()> {
        if self.pos.is_some() { return Ok(()) }
        let Some((done, last, px)) = self.bars(cx)? else { return Ok(()) };
        if self.last_bar.replace(last) == Some(last) { return Ok(()) }                  // do not buy again on the same bar
        if (last + self.bar_s * 1000) * 1000 <= self.out_us { return Ok(()) }               // the same for a bar that closed before the exit — no buying back 2 seconds after a disaster stop right after midnight, nor after a restart
        let Some((close, sma)) = sma_at(&done, self.sma) else { return Ok(()) };
        self.saw(cx, close, sma);
        if !(close > sma && px > 0.0) { return Ok(()) }                                  // no buying when it is not a number (NaN)
        if cx.stale { cx.tell(format!("{}: {} entry signal of a bar that closed before the restart — not entered, looking from the next bar on", self.name, self.coin)); return Ok(()) }      // decision 1 (user, 12-29): the signal of a past bar is not bought at the present price
        let size = cx.risk.engine_capital(&self.name) * self.deploy_frac * self.multiplier * self.max_pct.min(0.5);
        let Some(lease) = cx.allow(&self.name, &self.coin, size)? else { return Ok(()) };
        let r = self.open(cx, size);
        cx.end_reservation(lease);
        r
    }

    fn open(&mut self, cx: &mut Ctx, size: f64) -> Res<()> {
        let (bids, asks) = cx.book(&self.inst.id, &self.inst.symbol);
        if bids.is_empty() || asks.is_empty() || !(asks[0].price > 0.0 && bids[0].price > 0.0) { missed(cx, &self.name, &self.coin, NO_BOOK); return Ok(()) }      // can it be traded (with only one side of the book we could buy but not sell)
        let ts = cx.ts_us();
        let us = cx.clock.us();
        let pid = format!("directional_{}_{us:x}", self.coin);
        let o = Order { engine: &self.name, pid: &pid, inst: &self.inst.id, symbol: &self.inst.symbol, buy: true, why: "open", want: size, unit: "quote" };
        let Some(r) = cx.send(o, |cx| Ok(cx.spot(&self.name).market_buy(&self.inst.symbol, size, &bids, &asks, ts)))? else { self.again.add(&pid, Again::Open(size)); return Ok(()) };
        let x = match r { Ok(x) => x, Err(e) => { missed(cx, &self.name, &self.coin, &format!("the fill did not work {e:?}")); return Ok(()) } };
        let p = Position { pid, entry_us: us, opened_us: us, entry: x.avg_price, qty: x.filled, fee: x.fee, size_usd: size, sma_period: self.sma as i64 };
        let (pid, state) = (p.pid.clone(), p.state(&self.coin));
        self.pos = Some(p);
        cx.register_open(&pid, &self.name, &self.coin, size, &self.sector, &state)
    }

    fn close(&mut self, cx: &mut Ctx, reason: &str) -> Res<()> {
        let Some(p) = &self.pos else { return Ok(()) };
        let (bids, asks) = cx.book(&self.inst.id, &self.inst.symbol);
        let ts = cx.ts_us();
        if bids.is_empty() { self.again.later(cx, &p.pid, reason.into()); return Ok(()) }      // without an order book nothing is sent
        let o = Order { engine: &self.name, pid: &p.pid, inst: &self.inst.id, symbol: &self.inst.symbol, buy: false, why: "close", want: p.qty, unit: "base" };
        let Some(r) = cx.send(o, |cx| Ok(cx.spot(&self.name).market_sell(&self.inst.symbol, p.qty, &bids, &asks, ts)))? else { self.again.add(&p.pid, Again::Close(reason.into())); return Ok(()) };
        let x = match r { Ok(x) => x, Err(e) => { eprintln!("{}: closing failed {e:?} — again", self.name); self.again.later(cx, &p.pid, reason.into()); return Ok(()) } };
        let p = self.pos.take().unwrap();
        self.out_us = cx.clock.us();
        let exit = if x.avg_price > 0.0 { x.avg_price } else { p.entry };
        let gross = (exit - p.entry) * p.qty;
        let pnl = gross - p.fee - x.fee + 0.0;
        let meta = json!({"coin": self.coin, "entry_fee_usd": p.fee, "entry_price": p.entry, "entry_state": p.state(&self.coin), "exit_fee_usd": x.fee, "exit_price": exit, "funding_usd": 0.0,
                          "gross_usd": gross, "reason": reason, "side": "long"});
        let i = &self.inst;
        cx.record_close(&self.name, &p.pid, pnl, json!({"engine": self.name, "symbol": self.coin, "trade_type": "directional", "opened_at": iso_naive(p.opened_us), "closed_at": iso_naive(cx.clock.us()),
                                                       "size_usd": p.size_usd, "pnl_usd": pnl, "quantity": p.qty, "instrument_id": i.id, "asset_class": i.asset_class, "venue": i.venue, "currency": i.currency, "metadata": meta}))
    }
}

impl Engine for Directional {
    fn name(&self) -> &str { &self.name }
    fn bar_seconds(&self) -> i64 { self.bar_s }
    /// Entry → exit (close of a finished bar < SMA).
    fn on_bar_close(&mut self, cx: &mut Ctx) -> Res<()> {
        lack(cx, &self.name, &[(&self.inst, &self.tf, self.sma as i64 + 2)])?;
        if cx.entry_block.is_none() { self.enter(cx)? }
        if self.pos.is_none() { return Ok(()) }
        let now = self.bars(cx)?.and_then(|(done, _, _)| sma_at(&done, self.sma));
        if let Some((close, sma)) = now { self.saw(cx, close, sma) }
        match now { Some((close, sma)) if close < sma => self.close(cx, "sma_exit"), _ => Ok(()) }
    }
    fn series(&self) -> Vec<Series> {
        let i = &self.inst;
        vec![Series { id: i.id.clone(), venue: i.venue.clone(), market: i.market.clone(), base: i.base.clone(), tf: self.tf.clone() }]
    }
    fn redo(&mut self, cx: &mut Ctx) -> Res<()> {
        for (pid, a) in self.again.list(cx) {
            match a { Again::Open(size) => self.open(cx, size)?, Again::Close(r) => if self.open_ids().contains(&pid) { self.close(cx, &r)? } }
        }
        Ok(())
    }

    /// Even with the disaster stop switched off (0) we look whether prices come.
    fn held(&self) -> Vec<(String, String)> { self.pos.iter().filter(|_| self.sl_pct <= 0.0).map(|_| (self.inst.id.clone(), self.inst.symbol.clone())).collect() }
    fn guard_targets(&self) -> Vec<GuardTarget> {
        if self.sl_pct <= 0.0 { return vec![] }
        self.pos.iter().map(|p| GuardTarget { pid: p.pid.clone(), inst_id: self.inst.id.clone(), symbol: self.inst.symbol.clone(),
            pos: Pos { side: Side::Long, entry: p.entry, stop: Some(p.entry * (1.0 - self.sl_pct)), take_profit: None, liq_price: None, trail_pct: None, trail_peak: None, entered_at: None, leverage: 1.0 } }).collect()
    }
    fn guard_close(&mut self, cx: &mut Ctx, _: &str, reason: Reason) -> Res<()> {
        match reason { Reason::Stop => self.close(cx, "catastrophic_sl"), o => Err(format!("not a watch reason of directional: {o:?}")) }
    }
    fn open_ids(&self) -> Vec<String> { self.pos.iter().map(|p| p.pid.clone()).collect() }
    fn resume(&mut self, l: &Ledger) -> Res<()> {
        if let Some(t) = l.closes(&self.name)?.first() { self.out_us = parse_iso(&t.2)? }
        Ok(())
    }
    fn restore(&mut self, rows: &[RestoredOpen]) -> Res<()> {
        for o in rows {
            let v: Value = serde_json::from_str(o.state.as_deref().ok_or_else(|| format!("{}: no engine_state", o.pid))?).map_err(|e| format!("{}: {e}", o.pid))?;
            if self.pos.is_some() || s(&v, "coin")? != self.coin { return Err(format!("{}: a holding this engine cannot handle", o.pid)) }
            self.pos = Some(Position { pid: o.pid.clone(), entry_us: parse_iso(&s(&v, "entry_time")?)?, opened_us: parse_iso(&o.opened_at)?, entry: f(&v, "entry_price")?, qty: f(&v, "quantity")?,
                                       fee: f(&v, "entry_fee_usd")?, size_usd: o.size_usd, sma_period: v["sma_period"].as_i64().unwrap_or(self.sma as i64) });
        }
        Ok(())
    }
    fn open_rows(&self) -> Vec<Value> { self.pos.iter().map(|p| json!({"engine": self.name, "symbol": self.coin, "opened_at": iso_naive(p.opened_us), "size_usd": p.size_usd})).collect() }
}

pub fn build_replay(specs: &[Value], data: &Path) -> Res<(Vec<Box<dyn Engine>>, Ctx)> {
    let first = &specs[0];
    let mut cx = account(first, &s(first, "name")?)?;
    (cx.half_spread, cx.depth_usd) = (f(first, "half_spread")?, f(first, "depth_usd")?);
    let mut out: Vec<Box<dyn Engine>> = vec![];
    for v in specs {
        let e = Directional::from_spec(v)?;
        cx.risk.set_engine_ledger(&e.name, f(v, "seed_usd")?);
        cx.spots.insert(e.name.clone(), (account(v, &e.name)?.wallet, s(v, "wallet_key")?));
        let i = &e.inst;
        cx.market.add_bars_path(&i.symbol, e.bar_s, &read_candles(&data.join(format!("ohlcv/{}_{}.parquet", i.symbol, e.tf)))?, 24);
        cx.stores.insert((i.id.clone(), e.tf.clone()), BarStore::open(&data.join("market_snapshot/market"), &i.venue, &i.market, &i.base, &e.tf)?);
        cx.minutes.insert(i.symbol.clone(), read_minutes(&[data.join(format!("spot1m/k1m_{}.parquet", i.symbol))])?);
        out.push(Box::new(e));
    }
    Ok((out, cx))
}

pub fn build_live(v: &Value, store: &Path, md: &str, db: &Path) -> Res<(Box<dyn Engine>, Ctx)> {
    let e = Directional::from_spec(v)?;
    let mut cx = account(v, &e.name)?;
    go_live(v, &mut cx, db, Some(Quotes::new(md)), Some(store.into()))?;
    Ok((Box::new(e), cx))
}
