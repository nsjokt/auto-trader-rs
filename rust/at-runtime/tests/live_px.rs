//! Prices of holdings (px) in the status file: the desk (at-bot desk) makes the unrealised P&L of them — a price not received has to be gone at once. Review 1, no. 5.
#[path = "../../at-engines/tests/common/stop.rs"]
mod stop;
use at_core::guard::{Pos, Reason, Side};
use at_runtime::ledger::Ledger;
use at_runtime::live::{run, Cfg, Time};
use at_runtime::replay::{Ctx, Engine, GuardTarget, Res, Series};
use at_runtime::risk::{RestoredOpen, Risk, RiskLimits};
use at_runtime::wallet::SpotWallet;
use serde_json::{json, Value};
use std::path::PathBuf;

const T0: f64 = 1798200100.0;

/// p1 (BTC), a holding with a stop watch, and one watched only by symbol (ETH). After the tick at t0+5 the price of `lost` breaks off. seen = the status file as read by the tick at t0+10.
struct Two { status: PathBuf, lost: &'static str, seen: Vec<Value> }
impl Engine for Two {
    fn name(&self) -> &str { "two" }
    fn bar_seconds(&self) -> i64 { 86400 }
    fn on_bar_close(&mut self, _: &mut Ctx) -> Res<()> { Ok(()) }
    fn series(&self) -> Vec<Series> { vec![] }
    fn guard_targets(&self) -> Vec<GuardTarget> {
        vec![GuardTarget { pid: "p1".into(), inst_id: "BINANCE:BTCUSDT.SPOT".into(), symbol: "BTCUSDT".into(),
                           pos: Pos { side: Side::Long, entry: 100.0, stop: Some(50.0), take_profit: None, liq_price: None, trail_pct: None, trail_peak: None, entered_at: None, leverage: 1.0 } }]
    }
    fn held(&self) -> Vec<(String, String)> { vec![("BINANCE:ETHUSDT.SPOT".into(), "ETHUSDT".into())] }
    fn guard_close(&mut self, _: &mut Ctx, _: &str, _: Reason) -> Res<()> { Ok(()) }
    fn on_tick(&mut self, cx: &mut Ctx) -> Res<()> {
        self.seen.push(serde_json::from_str::<Value>(&std::fs::read_to_string(&self.status).unwrap()).unwrap()["px"].clone());
        if cx.clock.time() >= T0 + 5.0 { cx.market.overrides.remove(self.lost); }
        Ok(())
    }
    fn open_ids(&self) -> Vec<String> { vec!["p1".into()] }
    fn restore(&mut self, _: &[RestoredOpen]) -> Res<()> { Ok(()) }
    fn open_rows(&self) -> Vec<Value> { vec![] }
}

#[test]
fn a_lost_price_leaves_the_status_file_at_once() {
    for (lost, left) in [("BTCUSDT", json!({"ETHUSDT": 10.0})), ("ETHUSDT", json!({"p1": 100.0}))] {
        let d = std::env::temp_dir().join(format!("live_px_{lost}_{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        let status = d.join("two.status.json");
        let mut cx = Ctx::bare(SpotWallet::new(Default::default(), 0.0, 0.0, 0.0), Risk::new(1000.0, RiskLimits { max_orders_per_minute: 30, max_notional_per_coin_usd: 2000.0, max_positions_per_strategy: 5 }));
        cx.ledger = Some((Ledger::open(&d.join("trades.db"), &d.join("paper_state.db")).unwrap(), "w".into()));
        cx.market.overrides.insert("BTCUSDT".into(), 100.0);
        cx.market.overrides.insert("ETHUSDT".into(), 10.0);
        let mut eng = Two { status: status.clone(), lost, seen: vec![] };
        let cfg = Cfg { owner: "rust".into(), close_delay: 3.0, tick_s: 5.0, hb_s: 100.0, ttl_s: 300.0, poll_s: 1.0, mine: true, px_fail_s: 60.0, hold: None, window: (None, None), spec: None, fire_on_start: false, status: Some(status), end: Some(T0 + 11.0), cover: None };
        run(&mut eng, &mut cx, Time::Sim(T0), &cfg, &stop::stop(), |_, _| Ok(())).unwrap();
        let exits = serde_json::from_str::<Value>(&std::fs::read_to_string(&eng.status).unwrap()).unwrap()["exits"].clone();
        std::fs::remove_dir_all(&d).ok();
        assert_eq!(eng.seen[1], json!({"p1": 100.0, "ETHUSDT": 10.0}), "both are there before the cut");
        assert_eq!(eng.seen.last(), Some(&left), "{lost}: {:?}", eng.seen);
        assert_eq!(exits, json!({"p1": {"stop": 50.0, "tp": null}}), "the lines the guard watches");
    }
}

#[test]
fn restored_and_recovered_prices_appear_in_status_without_waiting_for_heartbeat() {
    let d = std::env::temp_dir().join(format!("live_px_init_{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let status = d.join("two.status.json");
    let mut cx = Ctx::bare(SpotWallet::new(Default::default(), 0.0, 0.0, 0.0), Risk::new(1000.0, RiskLimits { max_orders_per_minute: 30, max_notional_per_coin_usd: 2000.0, max_positions_per_strategy: 5 }));
    cx.ledger = Some((Ledger::open(&d.join("trades.db"), &d.join("paper_state.db")).unwrap(), "w".into()));
    cx.market.overrides.insert("BTCUSDT".into(), 100.0);
    cx.market.overrides.insert("ETHUSDT".into(), 10.0);
    let mut eng = Two { status: status.clone(), lost: "NONE", seen: vec![] };
    let cfg = Cfg { owner: "rust".into(), close_delay: 3.0, tick_s: 5.0, hb_s: 100.0, ttl_s: 300.0, poll_s: 1.0, mine: true, px_fail_s: 60.0, hold: None, window: (None, None), spec: None, fire_on_start: false, status: Some(status), end: Some(T0 + 6.0), cover: None };
    run(&mut eng, &mut cx, Time::Sim(T0), &cfg, &stop::stop(), |_, _| Ok(())).unwrap();
    std::fs::remove_dir_all(&d).ok();
    assert_eq!(eng.seen.first(), Some(&json!({"p1": 100.0, "ETHUSDT": 10.0})), "{:?}", eng.seen);
}

