//! 엔진과 조립 — 명세의 strategy 로 고른다(등록표 registry.rs, M107.1).
use at_core::guard::Side;
use at_runtime::limits::Limits;
use at_runtime::perp::{PerpRules, PerpWallet};
use at_runtime::quotes::Quotes;
use at_runtime::replay::{Ctx, Engine, Live, Res};
use at_runtime::risk::{Risk, RiskLimits, L0};
use at_runtime::wallet::SpotWallet;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

pub mod boot;
pub mod directional;
pub mod inputs;
pub mod manual;
pub mod plugin;
pub mod plugins;
pub mod registry;
pub mod spec;
/// Private strategies (M107.2) — present in the operating repository only; build.rs sets `cfg(private)` when the folder is there.
#[cfg(private)]
pub mod private;
#[cfg(private)]
pub use private::*;      // their engine modules keep their old paths (at_engines::<module>)

/// 리플레이 조립. 명세 여럿 = 한 계좌를 나누는 엔진들(목록 순서 = 봉 마감 처리 순서) — 등록표의 같은 묶음(group)이어야 하고, 여럿을 받는 전략(many)만.
pub fn build_replay(specs: &[Value], data: &Path) -> Res<(Vec<Box<dyn Engine>>, Ctx)> {
    let replay = |s: &Value| s["strategy"].as_str().and_then(registry::find).and_then(|x| x.replay.as_ref());
    match specs.first().and_then(replay) {
        Some(r) if (r.many || specs.len() == 1) && specs.iter().all(|s| replay(s).is_some_and(|x| x.group == r.group)) => (r.build)(specs, data),
        _ => Err("the spec's strategy is unknown or mixed".into()),
    }
}

/// 라이브 조립(엔진 하나). 봉 = 시세 저장소(계속 자람), 호가·펀딩 = 시세 서비스(md), 한도 원장 = db.
pub fn build_live(spec: &Value, store: &Path, md: &str, db: &Path) -> Res<(Box<dyn Engine>, Ctx)> {
    match spec["strategy"].as_str() {
        Some("manual") => manual::build_live(spec, md, db),
        x => match x.and_then(registry::find).and_then(|s| s.live) {
            Some(f) => f(spec, store, md, db),
            None if !spec["plugin"].is_null() => plugin::build_live(spec, store, md, db),      // a strategy file taken out while its engine held something: watch and close
            None => Err(format!("unknown strategy {x:?}")),
        },
    }
}

/// 하루 한 번 도는 엔진(미국 주식) — 봇이 등록표(daily)로 열어 그날까지 진행하고 지갑 파일에 저장한다.
pub trait Daily {
    fn advance(&mut self, until: &str) -> Res<usize>;
    fn save(&self) -> Res<()>;
    fn last_done(&self) -> Option<&str>;
    /// 진행하다 본, 사람이 알아야 할 일.
    fn notes(&self) -> &[String];
    /// 상태 요약(생존 줄·화면용).
    fn brief(&self) -> Value;
}
/// 설정 drain_only(명세 window 끝 = 0): 들고 있는 것을 다음 거래일 종가에 모두 팔고 다시 사지 않는다. 다른 엔진처럼 실시간만 본다 — 재생(open_at)은 전략 그대로.
pub fn drained(v: &Value) -> bool { v["window"][1] == 0.0 }

/// 명세의 이름 목록. 글자가 아닌 것이 섞이면 오류 — 빼거나 빈 이름으로 두면 그 종목이 말없이 사라진다.
#[cfg(private)]      // only the private strategies use it (M107.2)
pub(crate) fn names<T: FromIterator<String>>(v: &Value, k: &str) -> Res<T> {
    v[k].as_array().ok_or_else(|| format!("spec has no {k}"))?.iter().map(|x| x.as_str().map(String::from).ok_or_else(|| format!("spec {k}: holds something that is not a name ({x})"))).collect()
}
/// The last price — what a fill uses when one side of the book is empty. When it does not come the reason is told and it is 0 (a wallet does not fill at 0, it rejects).
pub(crate) fn last_px(cx: &Ctx, i: &Inst) -> f64 { cx.price(&i.id, &i.symbol).unwrap_or_else(|e| { eprintln!("last price not received — order book only: {e}"); 0.0 }) }
/// It was time to enter and it did not happen → a person is told (a mere record would look like 'no signal'). While an order's result is still being asked for, nothing is missed yet.
pub(crate) fn missed(cx: &mut Ctx, name: &str, coin: &str, why: &str) { if !cx.waiting(name) { cx.tell(format!("{name}: {coin} entry signal, but not entered — {why}")) } }
pub(crate) const NO_BOOK: &str = "no order book came, or one side is empty";
/// 라이브: 판단에 쓸 봉이 다 있나(종목, 주기, 개수). 모자라거나 가운데가 비면 알린다 — 엔진은 이때 '신호 없음'으로 넘어가 화면에서 구별되지 않는다. 판단은 바꾸지 않는다.
pub(crate) fn lack(cx: &mut Ctx, name: &str, want: &[(&Inst, &str, i64)]) -> Res<()> {
    if cx.live.is_none() { return Ok(()) }                              // 재생은 자료 앞쪽이 늘 짧다
    let mut bad = vec![];
    for (i, tf, n) in want { let have = cx.candles(&i.id, tf, *n)?.len() as i64; if have < *n { bad.push(format!("{} {tf} {have}/{n}", i.base)) } }
    if !bad.is_empty() { cx.tell(format!("{name}: too few bars to decide ({}) — this bar's decision is missing or less exact", bad.join(" · "))) }
    Ok(())
}

/// 결과를 모르는 주문 때문에 멈춘 일(포지션 id → 할 일). 결과가 나올 때까지 redo 가 같은 일을 다시 부른다.
#[derive(Clone)]
pub(crate) enum Again<O, R = String> { Open(O), Close(R) }
/// 하나가 오류여도 나머지를 다 한 뒤 첫 오류를 돌려준다 — 한 보유의 오류가 다른 보유의 청산을 막지 않는다.
pub(crate) fn each<T>(xs: Vec<T>, mut f: impl FnMut(T) -> Res<()>) -> Res<()> { xs.into_iter().fold(Ok(()), |r, x| r.and(f(x))) }
pub(crate) struct Redo<O, R = String>(Vec<(String, Again<O, R>)>);
impl<O: Clone, R: Clone> Redo<O, R> {
    pub fn new() -> Self { Redo(vec![]) }
    pub fn add(&mut self, pid: &str, a: Again<O, R>) { self.0.retain(|x| x.0 != pid); self.0.push((pid.into(), a)) }      // 나중 이유가 맞다
    /// 청산이 안 됐다(호가를 못 받음·원장이 잠김·체결 실패) → 다음 틱에 같은 이유로 다시(live.rs 가 redo 를 부른다). 다음 봉까지 두면 일봉 전략은 하루를 그대로 들고 있다.
    pub fn later(&mut self, cx: &mut at_runtime::replay::Ctx, pid: &str, why: R) { self.add(pid, Again::Close(why)); if !cx.waiting_pid(pid) { cx.unsold.push(pid.into()) } }      // 결과를 모르는 청산 주문이 나가 있으면 봇에 넘길 일이 아니다(두 번 판다)
    /// 아직 결과를 기다리는 것과 안 된 청산만 — 끝난 진입을 다시 부르면 새 주문이 된다.
    pub fn list(&mut self, cx: &mut at_runtime::replay::Ctx) -> Vec<(String, Again<O, R>)> {
        let unsold = std::mem::take(&mut cx.unsold);
        self.0.retain(|x| cx.waiting_pid(&x.0) || unsold.contains(&x.0));
        self.0.clone()
    }
}

// ── shared by the engines (moved out of two engine files, M107.1) ──
#[derive(Clone, Debug)]
pub struct Inst { pub id: String, pub symbol: String, pub venue: String, pub market: String, pub asset_class: String, pub currency: String, pub base: String }

pub(crate) fn f(v: &Value, k: &str) -> Res<f64> { v[k].as_f64().ok_or_else(|| format!("spec has no {k}")) }
pub(crate) fn s(v: &Value, k: &str) -> Res<String> { v[k].as_str().map(String::from).ok_or_else(|| format!("spec has no {k}")) }

/// 명세 insts(이름 → 종목).
pub(crate) fn insts(spec: &Value) -> Res<HashMap<String, Inst>> {
    spec["insts"].as_object().ok_or("spec has no insts")?.iter().map(|(c, v)| Ok((c.clone(), Inst {
        id: s(v, "id")?, symbol: s(v, "symbol")?, venue: s(v, "venue")?, market: s(v, "market")?,
        asset_class: s(v, "asset_class")?, currency: s(v, "currency")?, base: s(v, "base")?,
    }))).collect()
}

/// 보유와 함께 원장에 적는 종목 정보 — 설정에서 빠져도 이것으로 되살려(revive) 감시·청산한다.
pub(crate) fn inst_json(i: &Inst) -> Value { json!({"id": i.id, "symbol": i.symbol, "venue": i.venue, "market": i.market, "asset_class": i.asset_class, "currency": i.currency, "base": i.base}) }
/// 설정에서 뺐는데 보유가 남은 종목 → 적어 둔 정보로 되살린다. true = 되살림(새로 들어가지 않고 닫기만, 12-27 사용자 결정 8). 정보가 없으면 그대로 두고 부른 쪽이 오류를 낸다.
pub(crate) fn revive(have: &mut HashMap<String, Inst>, coin: &str, state: &Value) -> bool {
    if have.contains_key(coin) { return false }
    match insts(&json!({"insts": {coin: state["inst"]}})) { Ok(m) => { have.extend(m); true } Err(e) => { eprintln!("{coin}: the ledger has no symbol information — {e}"); false } }
}

/// ctx 를 상시 실행용으로(가상 시계 시험 = quotes·store 없이 과거 시세 그대로). 한도 원장 = db.
pub fn go_live(spec: &Value, cx: &mut Ctx, db: &Path, quotes: Option<Quotes>, store: Option<std::path::PathBuf>) -> Res<()> {
    let l = &spec["limits"];
    let lim = L0 { max_orders_per_minute: l["max_orders_per_minute"].as_u64().ok_or("limits")? as usize, max_notional_per_coin_usd: f(l, "max_notional_per_coin_usd")? };
    cx.live = Some(Live { quotes, store, limits: std::sync::Arc::new(std::sync::Mutex::new(Limits::new(db.into(), lim))),
                          lease: None, lost: Default::default() });
    Ok(())
}

/// 지갑·위험·장부(시세 없음).
pub(crate) fn account(spec: &Value, name: &str) -> Res<Ctx> {
    let wallet: BTreeMap<String, f64> = spec["wallet"].as_object().ok_or("wallet")?.iter().map(|(k, _)| Ok((k.clone(), f(&spec["wallet"], k)?))).collect::<Res<_>>()?;
    let l = &spec["limits"];
    let mut risk = Risk::new(f(spec, "initial_capital")?, RiskLimits {
        max_orders_per_minute: l["max_orders_per_minute"].as_u64().ok_or("limits")? as usize,
        max_notional_per_coin_usd: f(l, "max_notional_per_coin_usd")?,
        max_positions_per_strategy: l["max_positions_per_strategy"].as_u64().ok_or("limits")? as usize,
    });
    risk.set_engine_ledger(name, f(spec, "seed_usd")?);
    Ok(Ctx::bare(SpotWallet::new(wallet, f(spec, "spot_fee")?, f(spec, "latency_mean_bps")?, f(spec, "latency_jitter_bps")?), risk))
}

pub(crate) fn dir_str(d: Side) -> &'static str { if d == Side::Long { "long" } else { "short" } }

pub fn wallet(v: &Value) -> Res<(PerpWallet, String)> {
    let w = PerpWallet::new(f(&v["wallet"], "USDT")?, rules(&v["perp"])?, f(v, "latency_mean_bps")?, f(v, "latency_jitter_bps")?);
    let by = v["perps"].as_object().map_or(Ok(Default::default()), |o| o.iter().map(|(k, r)| Ok((k.clone(), rules(r)?))).collect::<Res<_>>())?;
    Ok((w.with_symbols(by), s(v, "wallet_key")?))
}

fn rules(r: &Value) -> Res<PerpRules> {
    let tiers = r["tiers"].as_array().ok_or("spec has no perp.tiers")?.iter().map(|t| Ok([0, 1, 2, 3].map(|i| t[i].as_f64()).into_iter().collect::<Option<Vec<_>>>().ok_or("perp.tiers shape")?.try_into().unwrap())).collect::<Res<Vec<[f64; 4]>>>()?;
    Ok(PerpRules { qty_step: f(r, "qty_step")?, qty_digits: r["qty_digits"].as_i64().map(|d| d as i32), min_cost: f(r, "min_cost")?, min_base: f(r, "min_base")?, fee: f(r, "fee")?, tiers, tier_by_qty: r["tier_by_qty"].as_bool().ok_or("perp.tier_by_qty")?, liq_fee: r["liq_fee"].as_f64() })
}

/// What the forced-liquidation alert adds about the private strategies (M107.2).
#[cfg(private)]
use private::LIQ_NOTE;
#[cfg(not(private))]
const LIQ_NOTE: &str = "";
/// 라이브 1분 점검: 보유 종목 지금 값으로 교차 청산을 확인하고(났으면 알린다) 증거금 상태(Python margin_status 모양)를 준다. 값이 하나라도 없으면 청산 판단을 하지 않는다.
pub(crate) fn margin_status(cx: &mut Ctx, name: &str, held: &[(String, Inst)]) -> Res<Value> {
    let marks: std::collections::HashMap<String, f64> = held.iter().map(|(_, i)| (i.symbol.clone(), last_px(cx, i))).collect();
    let us = cx.clock.us();
    let w = cx.perp(name)?;
    let gone = w.check_liquidation(&marks, us);
    if !gone.is_empty() { cx.save_all(name, &[], None)? }                            // 뒤이은 청산 정리가 늦어져도 강제 청산 사실은 남는다
    let w = cx.perp(name)?;
    let v = w.status(&marks).map_or_else(|| json!({"ok": false, "reason": "mark price unavailable", "positions": [], "liquidated": []}), |s| json!({
        "ok": true, "equity": s.equity, "maint": s.maint, "notional": s.notional, "effective_leverage": if s.equity > 0.0 { s.notional / s.equity } else { 0.0 }, "liquidated": gone,
        "positions": s.positions.iter().filter_map(|(k, d)| w.pos(k).map(|p| json!({"position_id": k, "symbol": p.symbol, "side": dir_str(p.side), "liq_distance_pct": (d * 10.0).round() / 10.0, "notional": p.qty * marks[&p.symbol]}))).collect::<Vec<_>>()}));
    if !gone.is_empty() {
        let syms: Vec<&str> = held.iter().filter(|(k, _)| gone.contains(k)).map(|(_, i)| i.symbol.as_str()).collect();
        eprintln!("{name}: cross liquidation {gone:?} — settled at once");
        cx.tell(format!("{} liquidated ({}) — settled at once{LIQ_NOTE}", gone.len(), syms.join(", ")))
    }
    Ok(v)
}
