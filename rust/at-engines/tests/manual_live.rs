//! Manual paper orders (M91 step 3): one request = once · stop · reasons for refusals · restart · an order of unknown result.
mod common;
use at_core::guard::evaluate_tick;
use at_engines::manual::Manual;
use at_engines::wallet;
use at_runtime::data::Candle;
use at_runtime::ledger::Ledger;
use at_runtime::orders::Answer;
use at_runtime::replay::{Ctx, Engine};
use at_runtime::risk::{Risk, RiskLimits};
use at_runtime::wallet::SpotWallet;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const T: f64 = 1_797_897_600.0;
struct Env { e: Manual, cx: Ctx, dir: PathBuf, t: f64 }

fn spec(min_cost: f64) -> Value {
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(common::root().join("tests/golden/m89/manual_spec.json")).unwrap()).unwrap();
    for (k, x) in [("strategy", json!("manual")), ("name", json!("manual")), ("wallet", json!({"USDT": 500.0})), ("wallet_key", json!("paper_futures_binance:manual"))] { v[k] = x }
    v["perp"]["min_cost"] = min_cost.into();
    for (_, r) in v["perps"].as_object_mut().unwrap() { r["min_cost"] = min_cost.into() }
    v
}
fn fresh(tag: &str) -> Env {
    let dir = std::env::temp_dir().join(format!("manual_{tag}_{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    boot(&dir, T)
}
/// Starts (again) from the ledger in that folder. Price = 100.
fn boot(dir: &Path, t: f64) -> Env { boot_min(dir, t, 0.0) }
/// min_cost = smallest order amount of the exchange.
fn boot_min(dir: &Path, t: f64, min_cost: f64) -> Env {
    let v = spec(min_cost);
    let mut e = Manual::from_spec(&v).unwrap();
    let mut risk = Risk::new(500.0, RiskLimits { max_orders_per_minute: 30, max_notional_per_coin_usd: 2000.0, max_positions_per_strategy: 5 });
    risk.set_engine_ledger("manual", 500.0);
    let mut cx = Ctx::bare(SpotWallet::new([].into(), 0.0, 0.0, 0.0), risk);
    cx.depth_usd = 1e9;
    let (w, key) = wallet(&v).unwrap();
    cx.perps.insert("manual".into(), (w, key.clone()));
    cx.ledger = Some((Ledger::open(&dir.join("t.db"), &dir.join("p.db")).unwrap(), key));
    cx.funding.insert("AAVEUSDT".into(), vec![]);
    cx.clock.set(t);
    let rows = cx.restore("manual", "2020-01-01").unwrap();
    e.resume(cx.ledger().unwrap()).unwrap();
    e.restore(&rows).unwrap();
    let mut v = Env { e, cx, dir: dir.into(), t };
    v.px(100.0);
    v
}
impl Env {
    fn db(&self) -> rusqlite::Connection { rusqlite::Connection::open(self.dir.join("t.db")).unwrap() }
    fn px(&mut self, px: f64) {
        self.cx.market = at_runtime::market::HistMarket::new();
        self.cx.market.add_bars_path("AAVEUSDT", 3600, &[Candle { t: self.t - 1.0, open: px, high: px, low: px, close: px, volume: 1.0 }], 1);
    }
    fn ask(&self, id: &str, coin: &str, side: &str, usd: f64, stop: f64) { self.ask_at(id, coin, side, usd, stop, self.t) }
    fn ask_at(&self, id: &str, coin: &str, side: &str, usd: f64, stop: f64, at: f64) {
        self.db().execute("INSERT INTO manual_orders (id, kind, coin, side, usd, stop_pct, created_at) VALUES (?, 'open', ?, ?, ?, ?, ?)", rusqlite::params![id, coin, side, usd, stop, at]).unwrap();
    }
    fn ask_close(&self, id: &str, pid: &str) { self.db().execute("INSERT INTO manual_orders (id, kind, position_id, created_at) VALUES (?, 'close', ?, ?)", rusqlite::params![id, pid, self.t]).unwrap(); }
    /// One tick of the live loop: check orders → watch the stop → requests.
    fn tick(&mut self) {
        self.t += 5.0;
        self.cx.clock.set(self.t);
        if self.cx.waiting("manual") { self.e.redo(&mut self.cx).unwrap() }
        for mut g in self.e.guard_targets() {
            let px = self.cx.price(&g.inst_id, &g.symbol).unwrap();
            if let Some(x) = evaluate_tick(&mut g.pos, px) { self.e.guard_close(&mut self.cx, &g.pid, x.reason).unwrap() }
        }
        self.e.on_tick(&mut self.cx).unwrap();
    }
    fn req(&self, id: &str) -> (String, String) { self.db().query_row("SELECT state, COALESCE(reason, '') FROM manual_orders WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap() }
    fn orders(&self) -> Vec<String> {
        let c = self.db();
        let mut q = c.prepare("SELECT purpose || ' ' || side || ' ' || state FROM orders ORDER BY rowid").unwrap();
        let v = q.query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
        v
    }
    fn cash(&self) -> f64 { self.cx.perps["manual"].0.usdt() }
    fn why(&self) -> Vec<String> { self.cx.trades.iter().map(|t| t["metadata"]["reason"].as_str().unwrap().to_string()).collect() }
}

#[test]
fn one_request_is_one_position_even_when_its_row_was_never_closed() {
    let mut v = fresh("once");
    v.ask("a1", "AAVE", "long", 100.0, 0.05);
    v.tick();
    assert_eq!((v.e.open_ids(), v.req("a1").0, v.orders()), (vec!["manual_a1".to_string()], "done".into(), vec!["open buy filled".to_string()]));
    assert!((v.cash() - 399.96).abs() < 0.05, "{}", v.cash());
    v.db().execute("UPDATE manual_orders SET state = 'new', done_at = NULL", []).unwrap();       // breaks off right after saving the fill, before the request row is settled
    let mut w = boot(&v.dir, v.t);
    assert_eq!(w.e.open_ids(), ["manual_a1"]);
    w.tick();
    assert_eq!((w.e.open_ids().len(), w.req("a1").0, w.orders().len()), (1, "done".into(), 1));
    w.px(94.0);                                                                                 // below the stop (95)
    w.tick();
    assert!(w.e.open_ids().is_empty() && w.why() == ["stop_loss"]);
    let pnl = w.cx.trades[0]["pnl_usd"].as_f64().unwrap();
    assert!(pnl < -6.0 && pnl > -6.3 && (w.cash() - (500.0 + pnl)).abs() < 1e-6, "{pnl} {}", w.cash());
    w.db().execute("UPDATE manual_orders SET state = 'new'", []).unwrap();                       // even if the same request shows up again after the close
    w.tick();
    assert!(w.e.open_ids().is_empty() && w.orders() == ["open buy filled", "close sell filled"] && w.req("a1").0 == "done");
}

#[test]
fn a_short_is_stopped_above_and_closed_by_hand() {
    let mut v = fresh("short");
    v.ask("s1", "AAVE", "short", 50.0, 0.02);
    v.ask("s2", "AAVE", "short", 50.0, 0.02);
    v.tick();
    assert_eq!(v.e.open_ids().len(), 2);
    v.ask_close("c1", "manual_s1");
    v.ask_close("c2", "manual_nope");
    v.tick();
    assert_eq!((v.e.open_ids(), v.why(), v.req("c1").0, v.req("c2")), (vec!["manual_s2".to_string()], vec!["manual_close".to_string()], "done".into(), ("done".into(), "already closed, or no such holding".into())));
    v.px(101.9);
    v.tick();
    assert_eq!(v.e.open_ids().len(), 1, "before the stop line (102)");
    v.px(102.1);
    v.tick();
    assert!(v.e.open_ids().is_empty() && v.why() == ["manual_close", "stop_loss"] && v.cx.trades[1]["pnl_usd"].as_f64().unwrap() < -1.0);
}

#[test]
fn bad_requests_are_refused_with_a_reason_and_touch_nothing() {
    let mut v = fresh("bad");
    for (id, coin, side, usd, stop, at, why) in [("b1", "AAVE", "long", 100.0, 0.0, T, "stop"), ("b2", "AAVE", "long", 498.0, 0.05, T, "not enough cash"), ("b3", "NOPE", "long", 100.0, 0.05, T, "symbol"),
                                                  ("b4", "AAVE", "up", 100.0, 0.05, T, "direction"), ("b5", "AAVE", "long", 1.0, 0.05, T, "too small"), ("b6", "AAVE", "long", 100.0, 0.05, T - 100.0, "an old request"),
                                                  ("b7", "AAVE", "long", f64::NAN, 0.05, T, "too small"), ("b8", "AAVE", "long", 100.0, 0.9, T, "stop")] {
        v.ask_at(id, coin, side, usd, stop, at);
        v.tick();
        let (st, r) = v.req(id);
        assert!(st == "rejected" && r.contains(why), "{id}: {st} {r}");
    }
    assert!(v.e.open_ids().is_empty() && v.orders().is_empty() && v.cash() == 500.0);
    for k in 0..6 { v.ask(&format!("n{k}"), "AAVE", "long", 20.0, 0.05); }                       // at most five holdings
    v.tick();
    assert!(v.e.open_ids().len() == 5 && v.req("n5").1.contains("limit"), "{:?}", v.req("n5"));
}

#[test]
fn an_unknown_order_is_asked_not_resent_and_a_restart_cancels_it() {
    let mut v = fresh("unknown");
    v.cx.venue = Some(Box::new(|_, n| if n < 2 { Answer::Unknown } else { Answer::Filled }));
    v.ask("u1", "AAVE", "long", 100.0, 0.05);
    v.ask("u2", "AAVE", "long", 100.0, 0.05);
    v.tick();
    assert_eq!((v.e.open_ids().len(), v.req("u1").0, v.orders(), v.cash()), (0, "new".into(), vec!["open buy unknown".to_string()], 500.0));
    v.tick();
    assert_eq!((v.req("u1").0, v.req("u2").0, v.orders().len()), ("new".into(), "new".into(), 1), "while the result is unknown the second request waits (it is not rejected)");
    v.tick();
    assert_eq!((v.e.open_ids(), v.req("u1").0, &v.orders()[..1]), (vec!["manual_u1".to_string()], "done".into(), &["open buy filled".to_string()][..]), "it asks for the same order and fills only once");
    let mut v = fresh("lost");
    v.cx.venue = Some(Box::new(|_, _| Answer::Unknown));
    v.ask("x1", "AAVE", "long", 100.0, 0.05);
    v.tick();
    let mut w = boot(&v.dir, v.t);                                                              // restarted without knowing the result = it never happened in the wallet
    w.tick();
    let (st, r) = w.req("x1");
    assert!(st == "rejected" && r.contains("not_sent") && w.e.open_ids().is_empty() && w.orders() == ["open buy not_sent"] && w.cash() == 500.0, "{st} {r} {:?}", w.orders());
}

/// Below the smallest order amount of the exchange the wallet refuses → settled with a reason a person can read, and the wallet is as it was.
#[test]
fn a_fill_the_wallet_refuses_is_explained() {
    let dir = std::env::temp_dir().join(format!("manual_min_{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let mut v = boot_min(&dir, T, 50.0);
    v.ask("m1", "AAVE", "long", 20.0, 0.05);
    v.tick();
    let (st, r) = v.req("m1");
    assert!(st == "rejected" && r.contains("minimum order") && v.orders() == ["open buy rejected"] && v.e.open_ids().is_empty() && v.cash() == 500.0, "{st} {r} {:?}", v.orders());
    v.ask("m2", "AAVE", "long", 60.0, 0.05);
    v.tick();
    assert_eq!((v.req("m2").0, v.e.open_ids().len()), ("done".into(), 1));
}

/// Bundle review 2, no. 4.
#[test]
fn manual_open_must_record_actual_rounded_notional_as_size_usd() {
    use at_engines::manual::Manual;
    use at_engines::wallet;
    use at_runtime::ledger::Ledger;
    use at_runtime::replay::{Ctx, Engine};
    use at_runtime::risk::{Risk, RiskLimits};
    use at_runtime::wallet::SpotWallet;
    use serde_json::json;

    let dir = std::env::temp_dir().join(format!("man_notional_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let spec = json!({
        "strategy": "manual", "name": "manual",
        "insts": {"AAVE": {"id": "BINANCE:AAVEUSDT.PERP", "symbol": "AAVEUSDT", "venue": "binance",
                           "market": "perp", "asset_class": "crypto", "currency": "USDT", "base": "AAVE"}},
        "wallet": {"USDT": 500.0}, "wallet_key": "paper_futures:manual",
        "latency_mean_bps": 0.0, "latency_jitter_bps": 0.0,
        "perp": {"qty_step": 0.0, "qty_digits": 1, "min_cost": 5.0, "min_base": 0.0,
                 "fee": 0.0004, "tiers": [], "tier_by_qty": false, "liq_fee": 0.0125}
    });
    let mut e = Manual::from_spec(&spec).unwrap();
    let l = Ledger::open(&dir.join("t.db"), &dir.join("p.db")).unwrap();
    e.resume(&l).unwrap();
    let c = rusqlite::Connection::open(dir.join("t.db")).unwrap();
    c.execute("INSERT INTO manual_orders (id, kind, coin, side, usd, stop_pct, created_at) VALUES ('req12345', 'open', 'AAVE', 'long', 74.0, 0.05, 1000.0)", []).unwrap();
    drop(c);

    let mut risk = Risk::new(500.0, RiskLimits { max_orders_per_minute: 30, max_notional_per_coin_usd: 2000.0, max_positions_per_strategy: 5 });
    risk.set_engine_ledger("manual", 500.0);
    let mut cx = Ctx::bare(SpotWallet::new([].into(), 0.0, 0.0, 0.0), risk);
    cx.depth_usd = 1e9;
    cx.perps.insert("manual".into(), wallet(&spec).unwrap());
    cx.ledger = Some((l, "paper_futures:manual".into()));
    cx.market.overrides.insert("AAVEUSDT".into(), 250.0);
    cx.clock.set(1001.0);

    e.on_tick(&mut cx).unwrap();
    let want = 0.2 * 250.0 * 1.0005; // $50.025
    let got = e.open_rows()[0]["size_usd"].as_f64().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!((got - want).abs() < 1e-6, "the ledger's size_usd is too large: got={got} != filled={want}");
}

/// The order of one tick in live.rs: redo (waiting or unsold) → stop watch (left out without a price) → requests → unsold only for what is still held.
fn live_tick(v: &mut Env) {
    v.t += 5.0;
    v.cx.clock.set(v.t);
    if v.cx.waiting("manual") || !v.cx.unsold.is_empty() { v.e.redo(&mut v.cx).unwrap() }
    for mut g in v.e.guard_targets() {
        let Ok(px) = v.cx.price(&g.inst_id, &g.symbol) else { continue };
        if let Some(x) = evaluate_tick(&mut g.pos, px) { v.e.guard_close(&mut v.cx, &g.pid, x.reason).unwrap() }
    }
    v.e.on_tick(&mut v.cx).unwrap();
    let open = v.e.open_ids();
    v.cx.unsold.retain(|p| open.contains(p));
}

#[test]
fn a_close_answered_rejected_is_not_carried_out_later_but_a_stop_is() {
    let none = at_runtime::market::HistMarket::new;
    let mut v = fresh("late_close");
    v.ask("a1", "AAVE", "long", 100.0, 0.05);
    v.tick();
    v.cx.market = none();                                     // neither price nor order book
    v.ask_close("c1", "manual_a1");
    for _ in 0..3 { live_tick(&mut v) }
    assert_eq!(v.req("c1").0, "new", "still tried");
    v.px(101.0);
    live_tick(&mut v);
    assert_eq!((v.e.open_ids().len(), v.why()), (0, vec!["manual_close".to_string()]), "quotes back within the minute: closed");

    let mut v = fresh("late_close2");
    v.ask("a1", "AAVE", "long", 100.0, 0.05);
    v.tick();
    v.cx.market = none();
    v.ask_close("c1", "manual_a1");
    for _ in 0..14 { live_tick(&mut v) }                      // 70 s
    assert!(v.req("c1").0 == "rejected" && v.req("c1").1.contains("press again"));
    v.px(103.0);
    live_tick(&mut v);
    assert_eq!((v.e.open_ids(), v.why()), (vec!["manual_a1".to_string()], vec![]), "told 'press again', so nothing is closed by itself");
    v.cx.market = none();
    v.e.guard_close(&mut v.cx, "manual_a1", at_core::guard::Reason::Stop).unwrap();      // a stop that found no order book
    for _ in 0..14 { live_tick(&mut v) }
    v.px(103.0);
    live_tick(&mut v);
    assert_eq!((v.e.open_ids().len(), v.why()), (0, vec!["stop_loss".to_string()]), "a stop is tried until it works");
}
