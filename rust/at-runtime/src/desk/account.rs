//! 계좌 감시·이자·자산 기록(D11·D12·D14~D16·D18·D20·D21·D31) — core/coordinator·circuit_breaker·wallet_plan·risk_manager 에서 옮긴 것. 숫자·간격·문구는 그대로.
use super::{event, iso, put, say, Cx, Spec};
use crate::ledger::{Db, Ledger, Res};
use crate::replay::parse_iso;
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};

// shortcut: config.yaml 의 값을 그대로 적음(시험 desk.rs 가 둘이 같은지 본다), 명세를 Rust 가 만들 때(at-bot spec) 거기서 읽게 고친다.
pub const FLOOR_APR: f64 = 0.03;            // account.floor_apr_annual
pub const REDUCE: f64 = 0.15;               // modifiers.dd_guard_reduce_pct
pub const FLAT: f64 = 0.25;                 // modifiers.dd_guard_flat_pct
const HEDGE_FUTURES: f64 = 0.5;             // isolation.sleeves of a two-market engine: futures seed 1/3 ÷ usable 2/3 (KRW: 2/3 ÷ 2/3 = 1)
const MARGIN_WARN: f64 = 30.0;              // coordinator margin_warn_distance_pct 기본값
const DAY: f64 = 86400.0;
const DARK_S: f64 = 60.0;                   // 보유 가격이 이만큼 비어야 실현 자본만으로 낙폭을 잰다(core/coordinator.DD_DARK_S) — 진입·재시작 직후나 깜빡이는 가격으로 막았다 풀었다 하지 않게

const DD_SLOT: &str = "dd_guard";           // 봇도 읽고 쓴다(coordinator._check_drawdown_guard)
const TRADES_SLOT: &str = "desk_trades";
const BLOCKS_SLOT: &str = "desk_blocks";
const NOT_TRADES: &str = "'floor', 'floor_anchor', 'adjustment'";      // core/db.NOT_TRADES

#[derive(Default)]
pub struct Account { at5: f64, at10: f64, at60: f64, at3600: f64, pub(super) dark: Option<f64>, breaker: Breaker, warned: HashSet<(String, String)> }

impl Account {
    /// 일 하나가 실패해도 나머지는 한다. 반환 = 첫 오류(묶음을 내려놓는다).
    pub fn step(&mut self, cx: &Cx, fx: &dyn Fn() -> Res<f64>) -> Res<()> {
        let now = cx.now;
        let due = |at: &mut f64, every: f64| { let d = now - *at >= every; if d { *at = now } d };
        let mut r = snapshot(cx);      // 매 초 — 자정 봉의 매매(8초 뒤)보다 먼저 적는다
        if due(&mut self.at5, 5.0) { r = r.and(self.trades(cx)) }
        if cx.now - self.at10 >= 90.0 { self.dark = None }      // 한동안 안 봤으면 그사이 가격이 왔는지 모른다 — 60초를 새로 기다린다
        if due(&mut self.at10, 10.0) { r = r.and(drawdown(cx, &mut self.dark)).and(self.pauses(cx)) }
        if due(&mut self.at60, 60.0) { r = r.and(self.margin(cx)).and(blocks(cx)) }
        if due(&mut self.at3600, 3600.0) { r = r.and(interest(cx)).and(wallets(cx, fx)) }
        if r.is_err() { (self.at5, self.at10, self.at60, self.at3600) = (0.0, 0.0, 0.0, 0.0) }      // 다시 맡으면 처음부터 — 못 한 이자를 한 시간 뒤로 미루지 않는다
        r
    }

    /// 새 진입·청산을 사건으로 적고 청산은 차단기에 넣는다. 사건이 이미 있으면(봇이 맡던 사이) 건너뛴다.
    fn trades(&mut self, cx: &Cx) -> Res<()> {
        let mine: HashSet<&str> = cx.specs.iter().filter(|s| s.coin()).map(|s| s.name.as_str()).collect();
        let bare = |sym: &str| sym.replace("USDT", "").replace("KRW-", "");
        let opened = cx.l.rows("SELECT position_id, engine, symbol, size_usd, COALESCE(sector, 'crypto'), trade_type FROM open_positions o WHERE NOT EXISTS
            (SELECT 1 FROM events e WHERE e.event_type = 'trade_entry' AND e.engine = o.engine AND instr(e.data, '\"' || o.position_id || '\"') > 0)", [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, f64>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?)))?;
        for (pid, eng, sym, size, sector, tt) in opened.into_iter().filter(|o| mine.contains(o.1.as_str())) {
            let (now, coin) = (cx.now, bare(&sym));
            cx.l.write(Db::Trades, Box::new(move |t| event(t, now, "trade_entry", Some(&eng), Some(&coin), "info", &format!("{eng} {sym} ENTRY size ${size:.2}"),
                &json!({"position_id": pid, "size_usd": size, "sector": sector, "trade_type": tt}))))?;
        }
        let last = match cx.l.strategy_state(TRADES_SLOT)?.and_then(|v| v["last_id"].as_i64()) {
            Some(i) => i,
            None => {      // 처음 맡음: 봇이 마지막으로 본 뒤의 것만. 거래가 없어도 바로 적는다 — 안 적으면 다음 기동 때 그 사이의 청산을 건너뛴다
                let i = cx.l.one("SELECT COALESCE(MAX(id), 0) + 0.0 FROM trades WHERE closed_at < ?", [iso(cx.now - 120.0)])? as i64;
                cx.l.save_strategy_state(TRADES_SLOT, &json!({"last_id": i}), &iso(cx.now))?;
                i
            }
        };
        let closed = cx.l.rows(&format!("SELECT id, engine, symbol, size_usd, pnl_usd, capital_after, closed_at, metadata FROM trades WHERE id > ? AND trade_type NOT IN ({NOT_TRADES}) ORDER BY id"), [last],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, f64>(3)?, r.get::<_, f64>(4)?, r.get::<_, f64>(5)?, r.get::<_, String>(6)?, r.get::<_, Option<String>>(7)?)))?;
        for (id, eng, sym, size, pnl, cap, at, meta) in closed.into_iter().filter(|c| mine.contains(c.1.as_str())) {
            let (now, coin, e, m) = (cx.now, bare(&sym), eng.clone(), meta.clone());
            // 같은 금액·같은 자본의 청산이 여럿일 수 있다(손익 0 이 되풀이될 때) → 사건 수와 거래 수를 견준다
            let fresh = cx.l.write(Db::Trades, Box::new(move |t| {
                t.execute("INSERT OR REPLACE INTO strategy_state (slot, data, updated) VALUES (?, ?, ?)", params![TRADES_SLOT, json!({"last_id": id}).to_string(), iso(now)])?;
                let have: i64 = t.query_row("SELECT COUNT(*) FROM events WHERE event_type = 'trade_exit' AND engine = ?1 AND CASE WHEN json_valid(data) THEN
                    abs(json_extract(data, '$.capital_after') - ?2) < 1e-6 AND abs(json_extract(data, '$.size_usd') - ?3) < 1e-6 ELSE 0 END", params![e, cap, size], |r| r.get(0))?;
                let want: i64 = t.query_row("SELECT COUNT(*) FROM trades WHERE engine = ?1 AND id <= ?2 AND abs(capital_after - ?3) < 1e-6 AND abs(size_usd - ?4) < 1e-6", params![e, id, cap, size], |r| r.get(0))?;
                if have >= want { return Ok(0) }
                event(t, now, "trade_exit", Some(&e), Some(&coin), if pnl < 0.0 { "warning" } else { "info" }, &format!("{e} {sym} closed PnL ${pnl:+.2} → capital ${cap:.2}"),
                      &json!({"pnl_usd": pnl, "capital_after": cap, "size_usd": size, "metadata": m}))
            }))?;
            if fresh == 0 { continue }
            let t = parse_iso(&at).map_or_else(|e| { eprintln!("{eng}: could not read the closing time — counted as just now: {e}"); cx.now }, |us| us as f64 / 1e6);
            if let Some(why) = self.breaker.on_close(&eng, t, pnl, meta.as_deref().unwrap_or("")) { trip(cx, &eng, &why, meta)? }
        }
        Ok(())
    }

    /// 정지·재개: 화면·메신저가 바꾼 active 와 마지막으로 반영한 effective_active 가 다르면 한 번 알리고 맞춘다.
    fn pauses(&mut self, cx: &Cx) -> Res<()> {
        let rows = cx.l.rows("SELECT engine_name, active, COALESCE(effective_active, 1), COALESCE(paused_reason, 'manual') FROM engine_control", [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0, r.get::<_, i64>(2)? != 0, r.get::<_, String>(3)?)))?;
        for (name, on, was, why) in rows.into_iter().filter(|r| cx.specs.iter().any(|s| s.coin() && s.name == r.0)) {
            if on && self.breaker.tripped(&name) { self.breaker.reset(&name) }
            if on == was { continue }
            let (now, n, w) = (cx.now, name.clone(), why.clone());
            let did = cx.l.write(Db::Trades, Box::new(move |t| {
                if t.execute("UPDATE engine_control SET effective_active = ?1 WHERE engine_name = ?2 AND active = ?1", params![on as i64, n])? == 0 { return Ok(0) }      // 그 사이 또 바뀜 → 다음에
                if on { event(t, now, "engine_resume", Some(&n), None, "info", &format!("{n} resumed"), &Value::Null) }
                else { event(t, now, "engine_pause", Some(&n), None, "warning", &format!("{n} paused (reason: {w})"), &json!({"reason": w})) }
            }))?;
            if did > 0 && !on { say(cx.state, cx.now, "warning", &format!("⏸️ Engine {name} paused — reason: {why}")) }
        }
        Ok(())
    }

    /// 선물 지갑마다 증거금 상태를 한 파일로 모으고, 청산까지 30% 안으로 새로 들어온 보유를 한 번 알린다. 점검과 청산은 엔진 몫이다.
    fn margin(&mut self, cx: &Cx) -> Res<()> {
        let mut venues = serde_json::Map::new();
        for s in cx.specs.iter().filter(|s| s.coin()) {
            let key = s.text("wallet_key")?;
            if !key.starts_with("paper_futures") { continue }
            let m = s.status(cx.now, 30.0).map(|v| v["margin"].clone()).filter(Value::is_object)
                .unwrap_or_else(|| json!({"ok": false, "reason": "no margin state from Rust", "positions": [], "liquidated": []}));
            let near: Vec<&Value> = m["positions"].as_array().into_iter().flatten().filter(|p| p["liq_distance_pct"].as_f64().is_some_and(|d| d < MARGIN_WARN)).collect();
            let keys: HashSet<_> = near.iter().map(|p| (key.to_string(), p["position_id"].as_str().unwrap_or("").to_string())).collect();
            let fresh = keys.iter().any(|k| !self.warned.contains(k));
            if m["ok"] == true { self.warned.retain(|k| k.0 != key) }      // 상태를 못 읽은 사이에 '벗어났다'로 세면 돌아올 때 또 알린다
            self.warned.extend(keys);
            if fresh {
                say(cx.state, cx.now, "warning", &format!("⚠️ {key} {}% to liquidation ({}) — effective leverage {}", near[0]["liq_distance_pct"], near[0]["symbol"].as_str().unwrap_or("?"), m["effective_leverage"].as_f64().map_or("unknown".into(), |x| format!("{x:.2}x"))));
            }
            venues.insert(key.into(), m);
        }
        put(&cx.state.join("margin_status.json"), &json!({"updated_at": format!("{}+00:00", iso(cx.now)), "venues": venues}))
    }
}

// ── 자본 ──

/// 계좌 자본 = 시작 자본 + 원장 손익 합. 못 읽으면 오류(0 으로 세지 않는다).
pub fn capital(cx: &Cx) -> Res<f64> { Ok(initial(cx)? + cx.l.total_pnl()?) }
fn initial(cx: &Cx) -> Res<f64> {
    let v = cx.specs.iter().filter(|s| s.coin()).map(|s| s.num("initial_capital")).collect::<Res<Vec<_>>>()?;
    match v.first() { Some(x) if v.iter().all(|y| y == x) => Ok(*x), _ => Err(format!("initial_capital is missing in the specs or differs: {v:?}")) }
}
/// Engine capital = seed + its own P&L since (a two-market engine includes its rebalancing P&L, risk_manager.set_engine_ledger).
fn engine_capital(l: &Ledger, s: &Spec) -> Res<f64> {
    let r = &s.v["rebalance"];
    let also = r["label"].as_str().filter(|_| r["credit_ledger"] == true).unwrap_or(&s.name);
    let pnl = l.one("SELECT COALESCE(SUM(pnl_usd), 0) + 0.0 FROM trades WHERE engine IN (?, ?) AND closed_at >= ?", params![s.name, also, s.text("since")?])?;
    Ok((s.num("seed_usd")? + pnl).max(0.0))
}
/// 평가손익 = 원장의 보유 × 엔진이 상태 파일에 적은 지금 가격(live.rs px). A hedge is 0. 가격을 하나라도 모르면 None — 0 으로 적지 않는다.
fn unrealized(cx: &Cx, s: &Spec) -> Res<Option<f64>> {
    let rows = cx.l.rows("SELECT position_id, trade_type, engine_state FROM open_positions WHERE engine = ? ORDER BY rowid", [&s.name], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)))?;
    let px = s.status(cx.now, 60.0).map(|v| v["px"].clone()).unwrap_or_default();
    Ok(rows.iter().filter(|r| !r.1.starts_with("hedged")).map(|(pid, _, st)| {
        let v: Value = serde_json::from_str(st.as_deref()?).ok()?;
        let (entry, qty) = (v["entry_price"].as_f64()?, v["quantity"].as_f64().or(v["filled_qty"].as_f64())?);
        let p = px[pid].as_f64().or_else(|| px[v["binance_symbol"].as_str()?].as_f64())?;
        match v["side"].as_str().or(v["direction"].as_str())? { "long" => Some((p - entry) * qty), "short" => Some((entry - p) * qty), _ => None }
    }).sum())
}

// ── 낙폭 감시 ──

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Dd { pub peak: Option<f64>, pub stage: Option<String> }      // stage = 낙폭 감시가 스스로 건 정지(REDUCING·HALTED)
#[derive(Debug, PartialEq)]
pub enum Act { Hold, Reduce(String), Halt(String), Recover }

/// 한 번 판정(core/modifiers.DrawdownGuard + coordinator._check_drawdown_guard). known = 보유 가격을 다 안다.
/// 가격을 모르면 실현 자본만으로 새 진입은 막되(REDUCING), 고점을 올리거나 정지를 풀지 않는다 — 평가손실이 빠진 자본은 실제보다 높다.
/// 전체 정지도 그동안은 걸지 않는다 — 평가이익이 빠진 거짓 낙폭일 수 있고 사람만 푼다. 막는 것은 둘이 같아(risk::check_l0) 늦어져도 새 진입은 없다.
pub fn judge(s: &mut Dd, state: &str, equity: f64, known: bool) -> Act {
    if s.stage.is_some() && state == "ACTIVE" { *s = Dd::default(); return Act::Hold }      // 사람이 풀었다 → 고점을 다음 값부터 새로 센다
    if equity.is_nan() || equity <= 0.0 { return Act::Hold }
    let Some(peak) = (if known { Some(s.peak.map_or(equity, |p| p.max(equity))) } else { s.peak }) else { return Act::Hold };
    s.peak = Some(peak);
    let dd = (equity - peak) / peak;
    let why = |lim: f64, what: &str| format!("__portfolio__ DD {:.1}% ≤ -{:.0}% → {what}", dd * 100.0, lim * 100.0);
    if s.stage.as_deref() == Some("HALTED") { return Act::Hold }      // 전량 정지는 사람만 푼다
    if known && dd <= -FLAT { s.stage = Some("HALTED".into()); return Act::Halt(why(FLAT, "all flat + m14")) }
    if dd <= -REDUCE {
        if s.stage.is_none() && state == "ACTIVE" { s.stage = Some("REDUCING".into()); return Act::Reduce(why(REDUCE, "reduce the size")) }      // a stop a person set first is not taken over — it would be lifted by itself on recovery
        return Act::Hold;
    }
    if known && s.stage.is_some() && state == "REDUCING" { s.stage = None; return Act::Recover }
    Act::Hold
}

fn drawdown(cx: &Cx, dark: &mut Option<f64>) -> Res<()> {
    let (state, reason, by) = cx.l.trading_state()?;
    let old = cx.l.strategy_state(DD_SLOT)?;
    let mut s = match &old {
        Some(v) => Dd { peak: v["peak"].as_f64(), stage: v["stage"].as_str().map(String::from) },
        // 처음 맡음: 고점 = 원장의 최고점(risk_manager._restored_peak_equity), 봇의 낙폭 감시가 걸어 둔 정지면 이어받는다
        None => Dd { peak: Some(initial(cx)? + cx.l.one("SELECT max(0.0, COALESCE(MAX(s), 0.0)) FROM (SELECT SUM(pnl_usd) OVER (ORDER BY closed_at, id) AS s FROM trades)", [])?),
                     stage: (by == "dd_guard" && state != "ACTIVE").then(|| state.clone()) },
    };
    let seen = old.as_ref().and_then(|v| v["state"].as_str()).unwrap_or(&state).to_string();
    let un: Option<f64> = cx.specs.iter().filter(|s| s.coin()).map(|s| unrealized(cx, s)).collect::<Res<Vec<_>>>()?.into_iter().sum();      // 하나라도 모르면 전부 뺀다 — 아는 것만 더하면 남의 손익이 빠진 가짜 낙폭·가짜 회복이 된다
    if un.is_some() { *dark = None } else if cx.now - *dark.get_or_insert(cx.now) < DARK_S { return Ok(()) }
    if s.stage.as_deref() == Some("REDUCING") && by != "dd_guard" && state != "ACTIVE" { s.stage = None }      // 사람이 덮어쓴 정지는 사람 것 — 회복 때 풀지 않는다
    let equity = capital(cx)? + un.unwrap_or(0.0);
    let act = judge(&mut s, &state, equity, un.is_some());
    let (to, why) = match &act { Act::Hold => (state.clone(), None), Act::Reduce(w) => ("REDUCING".into(), Some(format!("DD guard: {w}"))), Act::Halt(w) => ("HALTED".into(), Some(format!("DD guard: {w}"))),
                                 Act::Recover => ("ACTIVE".into(), Some("DD guard: recovered".to_string())) };
    let new = json!({"peak": s.peak, "stage": s.stage, "state": to});
    if old.as_ref() == Some(&new) { return Ok(()) }
    let halt = match &act { Act::Halt(w) => Some((w.clone(), json!({"dd": s.peak.map(|p| (equity - p) / p), "peak": s.peak, "equity": equity}))), _ => None };
    let (now, from) = (cx.now, state.clone());
    let done = cx.l.write(Db::Trades, Box::new(move |t| {
        let moved = |old: &str, new: &str, why: &str| event(t, now, if new == "HALTED" { "engine_pause" } else { "engine_resume" }, None, None, if new == "HALTED" { "critical" } else { "warning" },
            &format!("trading_state {old} → {new} ({why})"), &json!({"old": old, "new": new, "reason": why}));
        if seen != from { moved(&seen, &from, &format!("DB polling: {reason} (by {by})"))?; }      // 사람이 바꾼 것
        if let Some(w) = &why {
            if t.execute("UPDATE risk_state SET trading_state = ?, reason = ?, updated_at = ?, updated_by = 'dd_guard' WHERE id = 1 AND trading_state = ?", params![to, w, iso(now), from])? == 0 { return Err(rusqlite::Error::QueryReturnedNoRows) }      // 읽은 뒤 사람이 바꿨다 → 없던 일로 하고 다음에 다시
            moved(&from, &to, w)?;
        }
        if let Some((w, d)) = &halt { event(t, now, "circuit_breaker_trip", None, None, "critical", &format!("🚨 DD guard m14: portfolio HALTED ({w})"), d)?; }
        t.execute("INSERT OR REPLACE INTO strategy_state (slot, data, updated) VALUES (?, ?, ?)", params![DD_SLOT, new.to_string(), iso(now)])
    }));
    if let Err(e) = done { return if cx.l.trading_state()?.0 != state { Ok(()) } else { Err(e) } }
    match act {
        Act::Halt(w) => say(cx.state, cx.now, "emergency", &format!("🚨 Drawdown circuit breaker — the whole portfolio is stopped (HALTED).\n{w}\nCheck on the dashboard or in Discord, then !unhalt.")),
        Act::Reduce(w) => say(cx.state, cx.now, "warning", &format!("⚠️ Drawdown warning — new entries blocked (REDUCING).\n{w}")),
        _ => {}
    }
    Ok(())
}

// ── 연쇄 청산 차단기(core/circuit_breaker) ──

#[derive(Default)]
struct Seen { closes: VecDeque<f64>, zeros: u32, timeouts: VecDeque<f64>, tripped: bool }
#[derive(Default)]
pub struct Breaker(HashMap<String, Seen>);
const WINDOW_S: f64 = 60.0;

impl Breaker {
    /// 청산 하나(t = 청산 시각). 반환 = 이번에 새로 걸린 이유.
    pub fn on_close(&mut self, engine: &str, t: f64, pnl: f64, meta: &str) -> Option<String> {
        let s = self.0.entry(engine.into()).or_default();
        if s.closes.back().is_none_or(|b| t - b >= 15.0) { s.closes.push_back(t) }      // 한 번에 여러 종목을 닫는 것은 하나로 센다
        s.closes.retain(|x| *x >= t - WINDOW_S);
        let set = |k: &str| meta.split_once(&format!("'{k}': ")).is_some_and(|(_, v)| !["None", "False", "0,", "0}", "''"].iter().any(|n| v.starts_with(n)));
        if !["exit_partial", "exit_error", "exception", "error"].iter().any(|k| set(k)) { s.zeros = if pnl.abs() < 0.01 { s.zeros + 1 } else { 0 } }      // 청산 실패 표식은 세지도 지우지도 않는다
        if s.tripped { return None }
        let mut why = vec![];
        if s.closes.len() >= 3 { why.push(format!("{} closes in 60s", s.closes.len())) }
        if s.zeros >= 3 { why.push(format!("{} consecutive PnL=0", s.zeros)) }
        if set("transfer_timeout") {
            s.timeouts.push_back(t);
            s.timeouts.retain(|x| *x >= t - WINDOW_S);
            if s.timeouts.len() >= 2 { why.push(format!("{} transfer_timeouts in 60s", s.timeouts.len())) }
        }
        if meta.contains("'auto_rollback': False") { why.push("rollback failed".into()) }
        if why.is_empty() { return None }
        (s.tripped, s.zeros) = (true, 0);
        s.closes.clear();
        Some(format!("circuit_breaker:{}", why.join(" + ")))
    }
    fn tripped(&self, engine: &str) -> bool { self.0.get(engine).is_some_and(|s| s.tripped) }
    pub fn reset(&mut self, engine: &str) { self.0.remove(engine); }
}

/// 엔진 정지(engine_control 은 Rust 엔진이 진입 전에 읽는다) + 사건 + 긴급 알림.
fn trip(cx: &Cx, engine: &str, why: &str, meta: Option<String>) -> Res<()> {
    let (now, e, w) = (cx.now, engine.to_string(), why.to_string());
    cx.l.write(Db::Trades, Box::new(move |t| {
        t.execute("INSERT INTO engine_control (engine_name, active, paused_at, paused_reason, circuit_breaker_count, last_event_at, updated_at) VALUES (?1, 0, ?2, ?3, 1, ?2, ?2)
            ON CONFLICT(engine_name) DO UPDATE SET active = 0, paused_at = ?2, paused_reason = ?3, circuit_breaker_count = circuit_breaker_count + 1, last_event_at = ?2, updated_at = ?2", params![e, iso(now), w])?;
        event(t, now, "circuit_breaker_trip", Some(&e), None, "critical", &format!("🚨 Circuit breaker tripped: {e}"), &json!({"reason": w, "metadata": meta}))
    }))?;
    say(cx.state, cx.now, "emergency", &format!("🚨 Circuit Breaker — Engine `{engine}` stopped automatically.\nReason: {why}\nFix it, then Resume on the dashboard."));
    Ok(())
}

// ── 이자 ──

/// 노는 현금 이자(core/cash_floor.due_accrual). 하루가 안 지났으면 0.
pub fn accrual(idle: f64, elapsed: f64) -> f64 { if elapsed < DAY || idle <= 0.0 { 0.0 } else { idle * ((1.0 + FLOOR_APR).powf(elapsed / (365.25 * DAY)) - 1.0) } }

fn interest(cx: &Cx) -> Res<()> {
    let last = cx.l.rows("SELECT closed_at FROM trades WHERE engine = 'floor_income' ORDER BY id DESC LIMIT 1", [], |r| r.get::<_, String>(0))?;
    let cap = capital(cx)?;
    let (idle, paid, kind) = match last.first() {
        None => (0.0, 0.0, "floor_anchor"),                      // 첫 기준점(0원) — 다음부터 하루치
        Some(at) => {
            let idle = (cap - cx.l.one("SELECT COALESCE(SUM(size_usd), 0) + 0.0 FROM open_positions", [])?).max(0.0);
            (idle, accrual(idle, cx.now - parse_iso(at)? as f64 / 1e6), "floor")
        }
    };
    if paid <= 0.0 && kind == "floor" { return Ok(()) }
    interest_row(cx.l, kind, idle, paid, cap + paid, cx.now).map(|_| ())
}
/// 이자 줄. 봇(risk_manager.record_floor_income)과 같은 문장: 24시간 안의 줄이 없을 때만 → 둘이 겹쳐 돌아도 하루 한 줄. 반환 = 넣은 줄 수.
pub fn interest_row(l: &Ledger, kind: &'static str, idle: f64, paid: f64, after: f64, now: f64) -> Res<usize> {
    let (at, cut) = (iso(now), iso(now - DAY));
    l.write(Db::Trades, Box::new(move |t| t.execute("INSERT INTO trades (engine, symbol, trade_type, size_usd, pnl_usd, capital_after, opened_at, closed_at, metadata)
        SELECT 'floor_income', 'CASH', ?1, ?2, ?3, ?4, ?5, ?5, NULL WHERE NOT EXISTS (SELECT 1 FROM trades WHERE engine = 'floor_income' AND closed_at > ?6)", params![kind, idle, paid, after, at, cut])))
}

// ── 자산 기록 ──

/// 00:00 UTC 의 (엔진별 자본·평가손익) + TOTAL. 자정을 10분 넘겨 떴으면 그날은 건너뛴다(그때 값이 아니다).
fn snapshot(cx: &Cx) -> Res<()> {
    let day = (cx.now / DAY).floor() * DAY;
    if cx.now - day >= 600.0 { return Ok(()) }
    let at = format!("{}+00:00", iso(day));
    if cx.l.one("SELECT COUNT(*) + 0.0 FROM equity_snapshots WHERE at = ? AND engine = 'TOTAL'", [&at])? > 0.0 { return Ok(()) }
    let mut rows = cx.specs.iter().filter(|s| s.coin()).map(|s| Ok((s.name.clone(), engine_capital(cx.l, s)?, unrealized(cx, s)?))).collect::<Res<Vec<_>>>()?;
    rows.push(("TOTAL".into(), capital(cx)?, rows.iter().map(|r| r.2).sum()));      // 한 엔진이라도 모르면 합계도 모른다
    cx.l.write(Db::Trades, Box::new(move |t| {
        for (e, c, u) in &rows { t.execute("INSERT OR REPLACE INTO equity_snapshots (at, engine, capital, unrealized, equity, reason) VALUES (?, ?, ?, ?, ?, 'daily')", params![at, e, c, u, u.map(|u| c + u)])?; }
        Ok(rows.len())
    })).map(|_| ())
}

// ── 지갑이 배정 자본을 감당하나(core/wallet_plan) ──

fn wallets(cx: &Cx, fx: &dyn Fn() -> Res<f64>) -> Res<()> {
    let fx = fx().map_err(|e| eprintln!("USD/KRW not received — won wallets skipped this time: {e}")).ok();      // unknown shows as null in the status file
    let mut out = vec![];
    for s in cx.specs.iter().filter(|s| s.coin()) {
        let (alloc, held) = (engine_capital(cx.l, s)? * s.num("deploy_frac")?, cx.l.one("SELECT COALESCE(SUM(size_usd), 0) + 0.0 FROM open_positions WHERE engine = ?", [&s.name])?);
        let krw = s.v["wallets"]["krw"]["key"].as_str();
        for (key, asset, frac) in [(Some(s.text("wallet_key")?), "USDT", if krw.is_some() { HEDGE_FUTURES } else { 1.0 }), (krw, "KRW", 1.0)] {
            let (Some(key), Some(rate)) = (key, if asset == "KRW" { fx } else { Some(1.0) }) else { continue };
            let w = cx.l.state(key).unwrap_or_else(|e| { eprintln!("error: {e}"); None });
            let Some(cash) = w.as_ref().and_then(|w| w["balances"].as_object()).and_then(|b| b.get(asset).map_or(Some(0.0), Value::as_f64)) else { eprintln!("wallet state missing or unreadable {key} — skipped this time"); continue };      // money without an entry is 0, money that is not a number is unknown
            let tied = match w.as_ref().and_then(|w| w["short_positions"].as_object()) { Some(p) => p.values().map(|p| p["margin_used"].as_f64()).sum::<Option<f64>>(), None => Some(frac * held) };      // 선물 = 지갑의 실제 묶인 증거금
            let Some(tied) = tied else { eprintln!("could not read the margin tied up in the wallet {key} — skipped this time"); continue };
            let (have, need) = (cash / rate + tied, alloc * frac);
            if have < need * 0.98 { eprintln!("wallet short: {key} has ${have:.0} < needs ${need:.0} ({})", s.name) }
            out.push(json!({"key": key, "asset": asset, "cash": cash, "have_usd": have, "need_usd": need, "topup_usd": (need - have).max(0.0), "engines": [s.name]}));
        }
    }
    out.sort_by_key(|r| r["key"].as_str().unwrap_or("").to_string());
    put(&cx.state.join("wallet_status.json"), &json!({"at": cx.now, "fx": fx, "wallets": out}))
}

// ── 진입이 계속 막힘(risk_manager._record_block) ──

/// 이어진 막힘의 (첫 시각, 마지막 시각, 횟수). at = 막힌 시각(오래된 것부터). 막힘 사이가 봉 길이의 2배와 24시간 중 큰 쪽보다 벌어지면 새로 센다 — 일봉 엔진은 하루 한 번만 막힌다.
pub fn streak(at: &[f64], bar_s: f64) -> Option<(f64, f64, usize)> {
    let (gap, last) = ((2.0 * bar_s).max(DAY), *at.last()?);
    let n = 1 + at.windows(2).rev().take_while(|w| w[1] - w[0] <= gap).count();
    Some((at[at.len() - n], last, n))
}

fn blocks(cx: &Cx) -> Res<()> {
    let old = cx.l.strategy_state(BLOCKS_SLOT)?.unwrap_or_else(|| json!({}));
    let (mut told, mut r) = (old.clone(), Ok(()));
    for s in cx.specs.iter().filter(|s| s.coin()) {
        if cx.l.one("SELECT COUNT(*) + 0.0 FROM open_positions WHERE engine = ?", [&s.name])? > 0.0 { continue }      // 보유 중 막힘(자리가 참)은 정상
        let rows = cx.l.rows("SELECT blocked_at, layer, reason FROM risk_blocks WHERE engine = ?1 AND blocked_at > COALESCE((SELECT MAX(closed_at) FROM trades WHERE engine = ?1), '') ORDER BY id", [&s.name],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
        let at = rows.iter().map(|r| parse_iso(&r.0).map(|us| us as f64 / 1e6)).collect::<Res<Vec<_>>>()?;
        let bar = s.num("bar_seconds")?;
        let Some((since, last, n)) = streak(&at, bar) else { continue };
        let said = told[&s.name].as_f64().unwrap_or(0.0);
        if last - since < DAY || last <= said || cx.now - said < DAY || cx.now - last > (2.0 * bar).max(DAY) { continue }
        let (_, layer, reason) = &rows[rows.len() - 1];
        r = super::alert(cx.state, cx.now, "warning", &format!("⚠️ {} entries blocked for {:.0} hours ({n} times, 0 entries meanwhile): [{layer}] {reason} — check the sizing and limit settings", s.name, (last - since) / 3600.0));
        if r.is_err() { break }      // 앞 엔진에 말한 것은 적고 나간다
        told[&s.name] = cx.now.into();
    }
    if told != old { cx.l.save_strategy_state(BLOCKS_SLOT, &told, &iso(cx.now))? }
    r
}
