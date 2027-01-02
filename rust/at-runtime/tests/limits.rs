//! Limits shared by the account (limits.rs): reservations and ledger rows use up the same amount, the order rate survives a restart, a stop set anywhere blocks, and what cannot be read blocks.
//! (Until 2026-12-26 Python tests asked this; found missing in the check of 2027-01-02.)
use at_runtime::{ledger::Ledger, limits::Limits, replay::iso_naive, risk::L0};
use serde_json::{json, Value};
use std::path::PathBuf;

const T: f64 = 1_700_000_000.0;
struct Box { d: PathBuf, l: Limits, orders: usize }
impl Drop for Box { fn drop(&mut self) { std::fs::remove_dir_all(&self.d).ok(); } }      // only the temporary folder
impl Box {
    fn new(name: &str, orders: usize) -> Box {
        let d = std::env::temp_dir().join(format!("limits_{name}_{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();      // left by a run that was killed; there is usually none
        std::fs::create_dir_all(&d).unwrap();
        Ledger::open(&d.join("trades.db"), &d.join("paper_state.db")).unwrap();
        Box { l: Self::limits(&d, orders), d, orders }
    }
    fn limits(d: &PathBuf, orders: usize) -> Limits { Limits::new(d.join("trades.db"), L0 { max_orders_per_minute: orders, max_notional_per_coin_usd: 2000.0 }) }
    fn restart(&mut self) { self.l = Self::limits(&self.d, self.orders) }
    fn sql(&self, q: &str) { rusqlite::Connection::open(self.d.join("trades.db")).unwrap().execute_batch(q).unwrap() }
    fn hold(&self, id: &str, symbol: &str, usd: f64) { self.sql(&format!("INSERT INTO open_positions (position_id, engine, symbol, trade_type, size_usd, opened_at) VALUES ('{id}', 'e', '{symbol}', 'long', {usd}, '{}')", iso_naive((T * 1e6) as i64))) }
    fn ask(&mut self, v: Value) -> Value { self.l.handle(&v.to_string()) }
    /// "" = reserved, else the reason.
    fn want(&mut self, coin: &str, usd: f64, now: f64) -> String { let r = self.ask(json!({"op": "reserve", "engine": "e", "coin": coin, "notional": usd, "now": now})); if r["ok"] == true { String::new() } else { r["code"].as_str().unwrap().into() } }
    fn lease(&mut self, coin: &str, usd: f64, now: f64) -> Value { let r = self.ask(json!({"op": "reserve", "engine": "e", "coin": coin, "notional": usd, "now": now})); assert_eq!(r["ok"], true, "{r}"); r["lease"].clone() }
    fn end(&mut self, op: &str, lease: &Value, now: f64) -> bool { self.ask(json!({"op": op, "lease": lease, "now": now}))["ok"].as_bool().unwrap() }
}

#[test]
fn reservations_and_the_ledger_use_up_the_same_limit_of_a_coin() {
    let mut b = Box::new("coin", 30);
    let one = b.lease("BTC", 1500.0, T);
    assert_eq!(b.want("BTC", 600.0, T), "COIN_NOTIONAL_EXCEEDED");      // a reservation counts
    assert_eq!((b.want("BTC", 500.0, T), b.want("ETH", 600.0, T)), (String::new(), String::new()));      // 2,000 exactly, and another coin
    b.hold("p1", "BTCUSDT", 1500.0);
    assert!(b.end("commit", &one, T));      // from here on the row of the ledger counts
    assert_eq!(b.want("BTC", 0.01, T + 4.9), "COIN_NOTIONAL_EXCEEDED");
    assert_eq!(b.want("BTC", 500.0, T + 5.1), "");      // the 500 that were never confirmed are free after 5 seconds
    b.sql("DELETE FROM open_positions");
    let two = b.lease("BTC", 1500.0, T + 5.2);
    assert!(b.end("release", &two, T + 5.2));
    assert_eq!(b.want("BTC", 1500.0, T + 5.3), "");
    assert!(!b.end("commit", &two, T + 5.4), "it is gone");
    let three = b.lease("SOL", 1.0, T + 20.0);
    assert!(!b.end("commit", &three, T + 30.0), "one that ran out is not told as confirmed");
}
#[test]
fn the_orders_of_the_last_minute_survive_a_restart() {
    let mut b = Box::new("rate", 3);
    for (i, c) in ["A", "B", "C"].iter().enumerate() { assert_eq!(b.want(c, 1.0, T), ""); b.hold(&format!("p{i}"), c, 1.0) }
    assert_eq!((b.want("D", 1.0, T + 59.9), b.want("D", 1.0, T + 60.0)), ("RATE_LIMIT_EXCEEDED".into(), String::new()));
    b.restart();
    assert_eq!((b.want("D", 1.0, T + 30.0), b.want("D", 1.0, T + 61.0)), ("RATE_LIMIT_EXCEEDED".into(), String::new()));
}
#[test]
fn a_stop_set_on_the_screen_or_by_the_guard_blocks_and_the_stricter_wins() {
    let mut b = Box::new("stop", 30);
    b.sql("CREATE TABLE IF NOT EXISTS risk_state (id INTEGER PRIMARY KEY, trading_state TEXT)");
    for (screen, slot, want) in [("ACTIVE", "ACTIVE", ""), ("HALTED", "ACTIVE", "TRADING_HALTED"), ("ACTIVE", "REDUCING", "TRADING_REDUCING"), ("HALTED", "REDUCING", "TRADING_HALTED"), ("REDUCING", "HALTED", "TRADING_HALTED"),
        ("RESTING", "ACTIVE", "LEDGER_ERROR")] {      // a word it does not know is no permission
        b.sql(&format!("INSERT OR REPLACE INTO risk_state (id, trading_state) VALUES (1, '{screen}'); INSERT OR REPLACE INTO strategy_state (slot, data, updated) VALUES ('account_trading_state', '\"{slot}\"', '')"));
        assert_eq!(b.want("A", 1.0, T), want, "{screen} {slot}");
    }
}
#[test]
fn what_is_no_question_or_cannot_be_read_is_refused() {
    let mut b = Box::new("bad", 30);
    for raw in ["", "{", r#"{"op": "x"}"#, r#"{"op": "reserve"}"#, r#"{"op": "reserve", "engine": "e", "coin": "A", "notional": "9"}"#, r#"{"op": "reserve", "engine": "e", "coin": "", "notional": 9}"#] { assert_eq!(b.l.handle(raw)["code"], "BAD_REQUEST", "{raw}") }
    assert_eq!((b.want("A", 0.0, T), b.want("A", -5.0, T)), ("SIZE_INVALID".into(), "SIZE_INVALID".into()));
    b.l = Limits::new(b.d.join("none.db"), L0 { max_orders_per_minute: 30, max_notional_per_coin_usd: 2000.0 });
    assert_eq!(b.want("A", 1.0, T), "LEDGER_ERROR");
    assert!(!b.d.join("none.db").exists());
}
