//! 수동 모의 주문(M91 3단계) — 사람이 화면에서 넣은 요청(원장 manual_orders 표)을 전략과 같은 주문 길(Ctx::send)로 체결하고 손절을 감시한다.
//! 전략과 섞이지 않게 원장·지갑 파일이 따로다(명세 state_dir → at-bot). 무기한 1배, 손절 필수, 지갑 잔고 안에서만.
//! 한 요청 = 한 번: 포지션 id 를 요청 id 로 만든다 → 원장에 그 id 의 진입 주문이 있으면 다시 보내지 않는다(요청 줄의 상태는 표시일 뿐).
use crate::{account, f, go_live, inst_json, insts, revive, s, Inst};
use crate::{dir_str, margin_status, wallet};
use crate::{each, last_px, Again, Redo};
use at_core::guard::{Pos, Reason, Side};
use at_runtime::ledger::Ledger;
use at_runtime::orders::Order;
use at_runtime::perp::{funding_sum, PerpError};
use at_runtime::quotes::Quotes;
use at_runtime::replay::{iso_naive, parse_iso, Ctx, Engine, GuardTarget, Res, Series};
use at_runtime::risk::RestoredOpen;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;

pub const STALE_S: f64 = 60.0;         // 이보다 오래된 요청은 하지 않는다 — 엔진이 멈췄다 살아났을 때 묵은 주문이 뒤늦게 나가지 않게
const MIN_USD: f64 = 5.0;
const STOP: (f64, f64) = (0.001, 0.5);  // 손절 폭(비율) 허용 범위

struct Position { pid: String, coin: String, dir: Side, entry_us: i64, opened_us: i64, entry: f64, qty: f64, fee: f64, size_usd: f64, sl: f64, wallet_pid: String }

impl Position {
    fn state(&self) -> Value {
        json!({"position_id": self.pid, "coin": self.coin, "side": dir_str(self.dir), "entry_time": iso_naive(self.entry_us), "entry_price": self.entry, "quantity": self.qty, "entry_fee_usd": self.fee,
               "futures_position_id": self.wallet_pid, "sl_price": self.sl, "size_usd": self.size_usd})
    }
}

/// 진입 요청 한 줄.
#[derive(Clone)]
struct Req { id: String, pid: String, coin: String, long: bool, usd: f64, stop: f64 }

pub struct Manual { name: String, insts: HashMap<String, Inst>, dropped: Vec<String>, pos: Vec<Position>, again: Redo<Req> }

impl Manual {
    pub fn from_spec(v: &Value) -> Res<Self> {
        if v["strategy"] != "manual" { return Err("not a manual spec".into()) }
        Ok(Manual { name: s(v, "name")?, insts: insts(v)?, dropped: vec![], pos: vec![], again: Redo::new() })
    }
    fn has(&self, pid: &str) -> bool { self.pos.iter().any(|p| p.pid == pid) }

    /// 새 요청을 차례로. 끝난 요청은 done·rejected(이유)로 적는다 — 못 적으면 오류(다음 틱에 다시 봐도 두 번 체결하지 않는다).
    fn requests(&mut self, cx: &mut Ctx) -> Res<()> {
        for r in cx.ledger()?.manual_new()? {
            let text = |k: &str| r[k].as_str().unwrap_or_default().to_string();
            let (id, old) = (text("id"), cx.clock.time() - r["created_at"].as_f64().unwrap_or(0.0) > STALE_S);
            let end = |cx: &Ctx, state: &str, why: &str| cx.ledger()?.manual_set(&id, state, (!why.is_empty()).then(|| why.to_string()));
            if r["kind"] == "close" {
                let pid = text("position_id");
                if cx.waiting_pid(&pid) { continue }                                   // 청산 결과를 묻는 중 — redo 가 잇는다
                if !self.has(&pid) { end(cx, "done", "already closed, or no such holding")?; continue }
                if old { end(cx, "rejected", "an old request — press again")?; continue }
                self.close(cx, &pid, "manual_close")?;
                if !self.has(&pid) { end(cx, "done", "")? }                            // 못 닫았으면(호가 없음) 다음 틱에 다시
                continue;
            }
            let q = Req { pid: format!("manual_{id}"), id: id.clone(), coin: text("coin"), long: r["side"] == "long", usd: r["usd"].as_f64().unwrap_or(0.0), stop: r["stop_pct"].as_f64().unwrap_or(0.0) };
            if cx.waiting_pid(&q.pid) { continue }
            match cx.ledger()?.order_state(&q.pid, "open")?.as_deref() {               // 이 요청으로 이미 보낸 주문이 있나(요청 줄을 못 적고 끊겼을 때)
                Some("filled") => { end(cx, "done", "")?; continue }
                Some(x) => { end(cx, "rejected", &format!("the previous attempt ended without a fill ({x}) — the wallet is unchanged, enter it again"))?; continue }
                None => {}
            }
            let free = cx.perp(&self.name)?.usdt();
            let no = if r["kind"] != "open" { "unknown request" } else if old { "an old request — enter it again" } else if cx.entry_block.is_some() { "new orders are blocked by an engine error" }
                else if !self.insts.contains_key(&q.coin) || self.dropped.contains(&q.coin) { "this symbol cannot be ordered" } else if r["side"] != "long" && r["side"] != "short" { "the direction is long or short" }
                else if !(STOP.0..=STOP.1).contains(&q.stop) { "a stop distance is needed (0.1%~50%)" } else if !(q.usd >= MIN_USD) { "the amount is too small" }
                else if q.usd > free * 0.995 { "not enough cash" } else { "" };                  // 0.5% = share for the fee
            if !no.is_empty() { end(cx, "rejected", &if no == "not enough cash" { format!("not enough cash — ${free:.2} can be used") } else { no.to_string() })?; continue }
            if cx.waiting(&self.name) { continue }                                     // 다른 주문의 결과를 모르는 동안은 새로 보내지 않는다(요청은 남는다 → 60초 뒤 오래된 요청)
            let Some(lease) = cx.allow(&self.name, &q.coin, q.usd)? else { end(cx, "rejected", "blocked by a limit (number of holdings, orders per minute or amount per symbol)")?; continue };
            let r = self.try_open(cx, &q);
            cx.end_reservation(lease);
            r?;
        }
        Ok(())
    }

    /// 진입하고 요청 줄을 맺는다. 결과를 아직 모르면 그대로 둔다.
    fn try_open(&mut self, cx: &mut Ctx, q: &Req) -> Res<()> {
        match self.open(cx, q)? {
            Some(why) => cx.ledger()?.manual_set(&q.id, "rejected", Some(why)),
            None if self.has(&q.pid) => cx.ledger()?.manual_set(&q.id, "done", None),
            None => Ok(()),
        }
    }

    /// 반환 = 거절 이유. None = 체결됐거나 아직 모름.
    fn open(&mut self, cx: &mut Ctx, q: &Req) -> Res<Option<String>> {
        let i = self.insts.get(&q.coin).ok_or("no such symbol")?.clone();
        let Some((bids, asks)) = cx.order_book(&i.id, &i.symbol) else { return Ok(None) };       // 자리를 잃음
        if bids.is_empty() || asks.is_empty() || !(asks[0].price > 0.0 && bids[0].price > 0.0) { return Ok((!cx.waiting_pid(&q.pid)).then(|| "order book not received".into())) }
        let (last, us, dir) = (last_px(cx, &i), cx.clock.us(), if q.long { Side::Long } else { Side::Short });
        let wallet_pid = format!("paper_{}_{}", dir_str(dir), q.id);
        let o = Order { engine: &self.name, pid: &q.pid, inst: &i.id, symbol: &i.symbol, buy: q.long, why: "open", want: q.usd, unit: "quote" };
        let Some(r) = cx.send(o, |cx| Ok(cx.perp(&self.name)?.open(&wallet_pid, &i.symbol, dir, q.usd, (&bids, &asks), last, us)))? else { self.again.add(&q.pid, Again::Open(q.clone())); return Ok(None) };
        let x = match r {
            Ok(x) => x,
            Err(PerpError::MinNotional | PerpError::ZeroQty) => return Ok(Some("smaller than this symbol's minimum order — raise the amount".into())),
            Err(PerpError::Insufficient) => return Ok(Some("not enough margin".into())),
            Err(e) => return Ok(Some(format!("the fill did not work: {e:?}"))),
        };
        let sl = x.price * if q.long { 1.0 - q.stop } else { 1.0 + q.stop };
        let p = Position { pid: q.pid.clone(), coin: q.coin.clone(), dir, entry_us: us, opened_us: us, entry: x.price, qty: x.qty, fee: x.fee, size_usd: x.qty * x.price, sl, wallet_pid };      // 산 만큼만 적는다(주문 단위로 내린 나머지는 쓰지 않은 돈)
        let mut state = p.state();
        state["inst"] = inst_json(&i);      // 종목이 목록에서 빠져도 감시·청산한다(restore)
        let size = p.size_usd;
        self.pos.push(p);
        cx.register_open_as("manual", &q.pid, &self.name, &q.coin, size, "manual", &state, &[])?;
        Ok(None)
    }

    fn close(&mut self, cx: &mut Ctx, pid: &str, reason: &str) -> Res<()> {
        let k = self.pos.iter().position(|p| p.pid == pid).ok_or("no such position")?;
        let i = self.insts.get(&self.pos[k].coin).ok_or("no such symbol")?.clone();
        let last = last_px(cx, &i);
        let fund = cx.funding_try(&i.id, &i.symbol, self.pos[k].entry_us.div_euclid(1000), cx.clock.us().div_euclid(1000));
        let Some((bids, asks)) = cx.order_book(&i.id, &i.symbol) else { self.again.later(cx, pid, reason.into()); return Ok(()) };
        let us = cx.clock.us();
        let o = Order { engine: &self.name, pid, inst: &i.id, symbol: &i.symbol, buy: self.pos[k].dir == Side::Short, why: "close", want: self.pos[k].qty, unit: "base" };
        let Some(r) = cx.send(o, |cx| Ok(cx.perp(&self.name)?.close(&self.pos[k].wallet_pid, (&bids, &asks), last, fund.as_deref().unwrap_or(&[]), us)))? else { self.again.add(pid, Again::Close(reason.into())); return Ok(()) };
        let x = match r {
            Ok(x) => x,
            Err(PerpError::NotFound) => return Err(format!("{pid}: held in the ledger but not in the futures wallet — a person has to check")),
            Err(e) => { eprintln!("{}: {pid} closing failed {e:?} — again", self.name); self.again.later(cx, pid, reason.into()); return Ok(()) }
        };
        cx.funding_lost(&self.name, &i.symbol, &fund);
        let fund = fund.unwrap_or_default();
        let p = self.pos.remove(k);
        let gross = if p.dir == Side::Long { (x.price - p.entry) * p.qty } else { (p.entry - x.price) * p.qty };
        let funding = funding_sum(&fund, p.entry * p.qty, p.dir, p.entry_us.div_euclid(1000), x.until_us.div_euclid(1000));
        let pnl = gross - p.fee - x.fee + funding + x.waived;
        let meta = json!({"coin": p.coin, "entry_fee_usd": p.fee, "entry_price": p.entry, "entry_state": p.state(), "exit_fee_usd": x.fee, "exit_price": x.price, "funding_usd": funding, "gross_usd": gross,
                          "reason": reason, "side": dir_str(p.dir)});
        cx.record_close(&self.name, pid, pnl, json!({"engine": self.name, "symbol": p.coin, "trade_type": "manual", "opened_at": iso_naive(p.opened_us), "closed_at": iso_naive(us), "size_usd": p.size_usd,
                                                    "pnl_usd": pnl, "quantity": p.qty, "instrument_id": i.id, "asset_class": i.asset_class, "venue": i.venue, "currency": i.currency, "metadata": meta}))
    }
}

impl Engine for Manual {
    fn name(&self) -> &str { &self.name }
    fn bar_seconds(&self) -> i64 { 86_400 }
    fn on_bar_close(&mut self, _: &mut Ctx) -> Res<()> { Ok(()) }                // 봉을 보지 않는다
    fn series(&self) -> Vec<Series> { vec![] }
    fn continuous(&self) -> bool { true }                                         // 틱마다 요청을 본다 → 오류로 막힌 상태도 틱마다 다시 읽는다
    fn on_tick(&mut self, cx: &mut Ctx) -> Res<()> { if cx.broken.is_some() { return Ok(()) } self.requests(cx) }
    fn redo(&mut self, cx: &mut Ctx) -> Res<()> {
        each(self.again.list(cx), |(pid, a)| match a { Again::Open(q) => self.try_open(cx, &q), Again::Close(r) => if self.has(&pid) { self.close(cx, &pid, &r) } else { Ok(()) } })
    }
    fn guard_targets(&self) -> Vec<GuardTarget> {
        self.pos.iter().filter_map(|p| Some(GuardTarget { pid: p.pid.clone(), inst_id: self.insts.get(&p.coin)?.id.clone(), symbol: self.insts.get(&p.coin)?.symbol.clone(),
            pos: Pos { side: p.dir, entry: p.entry, stop: Some(p.sl), take_profit: None, liq_price: None, trail_pct: None, trail_peak: None, entered_at: None, leverage: 1.0 } })).collect()
    }
    fn guard_close(&mut self, cx: &mut Ctx, pid: &str, reason: Reason) -> Res<()> {
        match reason { Reason::Stop => self.close(cx, pid, "stop_loss"), o => Err(format!("not a watch reason of manual: {o:?}")) }
    }
    fn margin(&mut self, cx: &mut Ctx) -> Res<Option<Value>> {
        let held = self.pos.iter().map(|p| Ok((p.wallet_pid.clone(), self.insts.get(&p.coin).ok_or("no such symbol")?.clone()))).collect::<Res<Vec<_>>>()?;
        let v = margin_status(cx, &self.name, &held)?;
        let gone = cx.perp(&self.name)?.liquidated_ids();
        let dead = self.pos.iter().filter(|p| gone.contains(&p.wallet_pid)).map(|p| p.pid.clone()).collect::<Vec<_>>();
        each(dead, |pid| self.close(cx, &pid, "liquidated"))?;
        Ok(Some(v))
    }
    fn open_ids(&self) -> Vec<String> { self.pos.iter().map(|p| p.pid.clone()).collect() }
    fn resume(&mut self, l: &Ledger) -> Res<()> { l.manual_init() }
    fn restore(&mut self, rows: &[RestoredOpen]) -> Res<()> {
        for o in rows {
            let v: Value = serde_json::from_str(o.state.as_deref().ok_or_else(|| format!("{}: no engine_state", o.pid))?).map_err(|e| format!("{}: {e}", o.pid))?;
            let coin = s(&v, "coin")?;
            if revive(&mut self.insts, &coin, &v) { self.dropped.push(coin.clone()) }
            if !self.insts.contains_key(&coin) { return Err(format!("{}: symbol {coin} is not in the spec — it cannot be watched", o.pid)) }
            let dir = match v["side"].as_str() { Some("long") => Side::Long, Some("short") => Side::Short, x => return Err(format!("{}: direction {x:?}", o.pid)) };
            self.pos.push(Position { pid: o.pid.clone(), coin, dir, entry_us: parse_iso(&s(&v, "entry_time")?)?, opened_us: parse_iso(&o.opened_at)?, entry: f(&v, "entry_price")?, qty: f(&v, "quantity")?,
                                     fee: f(&v, "entry_fee_usd")?, size_usd: o.size_usd, sl: f(&v, "sl_price")?, wallet_pid: s(&v, "futures_position_id")? });
        }
        Ok(())
    }
    fn open_rows(&self) -> Vec<Value> { self.pos.iter().map(|p| json!({"engine": self.name, "symbol": p.coin, "opened_at": iso_naive(p.opened_us), "size_usd": p.size_usd})).collect() }
}

pub fn build_live(v: &Value, md: &str, db: &Path) -> Res<(Box<dyn Engine>, Ctx)> {
    let e = Manual::from_spec(v)?;
    let mut cx = account(v, &e.name)?;
    cx.perps.insert(e.name.clone(), wallet(v)?);
    go_live(v, &mut cx, db, Some(Quotes::new(md)), None)?;
    Ok((Box::new(e), cx))
}
