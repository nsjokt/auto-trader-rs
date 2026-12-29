//! The board and the engine list with the example strategy only — the public copy's own proof that the screens read an operating folder.
//! A hand-made folder of its own (two `directional` engines); expected values are counted by hand from the numbers written here. Runs the same with or without the private strategies.
use at_data::httpd::{Body, Req};
use at_web::ctx::Ctx;
use at_web::route::{all, App};
use serde_json::{json, Value};
use std::path::PathBuf;

const NOW: f64 = 1_798_200_000.0;      // 2026-12-25T12:00:00Z
const BTC: &str = "directional_binance_btc_1d";
const ETH: &str = "directional_binance_eth_1d";

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("at-web-pub-{tag}-{}", std::process::id()));
        if p.exists() { std::fs::remove_dir_all(&p).unwrap() }
        std::fs::create_dir_all(p.join("data/rust")).unwrap();
        Tmp(p.canonicalize().unwrap())
    }
    fn json(&self, rel: &str, v: Value) { let p = self.0.join(rel); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, v.to_string()).unwrap() }
    fn sql(&self, q: &str) { rusqlite::Connection::open(self.0.join("data/trades.db")).unwrap().execute_batch(q).unwrap() }
}
impl Drop for Tmp { fn drop(&mut self) { std::fs::remove_dir_all(&self.0).unwrap() } }

/// BTC: started with 1000, one closed trade +12.5, one open position. ETH: paused by a person, nothing held.
fn folder(tag: &str) -> Tmp {
    let d = Tmp::new(tag);
    d.sql(&format!("
        CREATE TABLE trades (id INTEGER PRIMARY KEY, engine TEXT, symbol TEXT, trade_type TEXT, size_usd REAL, pnl_usd REAL, capital_after REAL, opened_at TEXT, closed_at TEXT, metadata TEXT);
        CREATE TABLE open_positions (position_id TEXT PRIMARY KEY, engine TEXT, symbol TEXT, trade_type TEXT, size_usd REAL, opened_at TEXT, engine_state TEXT);
        CREATE TABLE orders (id TEXT, engine TEXT, position_id TEXT, instrument_id TEXT, symbol TEXT, side TEXT, purpose TEXT, state TEXT, decided_at TEXT, sent_at TEXT, filled_at TEXT, saved_at TEXT);
        CREATE TABLE risk_blocks (id INTEGER PRIMARY KEY, blocked_at TEXT, engine TEXT, layer TEXT, reason TEXT, code TEXT);
        CREATE TABLE engine_control (engine_name TEXT PRIMARY KEY, active INTEGER, paused_at TEXT, paused_reason TEXT, circuit_breaker_count INTEGER NOT NULL DEFAULT 0, last_event_at TEXT, updated_at TEXT NOT NULL, strategy_type TEXT, exchange TEXT, coin TEXT, interval TEXT, effective_active INTEGER DEFAULT 1, regime_at TEXT);
        CREATE TABLE deploy_roster (engine_name TEXT, strategy TEXT, aux INTEGER, status TEXT, state_path TEXT, group_label TEXT, legs TEXT);
        INSERT INTO trades (engine, symbol, trade_type, size_usd, pnl_usd, opened_at, closed_at, metadata) VALUES ('{BTC}', 'BTC', 'directional', 250.0, 12.5, '2026-12-20T00:00:08', '2026-12-23T00:00:08', NULL);
        INSERT INTO open_positions VALUES ('p1', '{BTC}', 'BTC', 'directional', 260.0, '2026-12-24T00:00:08', NULL);
        INSERT INTO engine_control (engine_name, active, effective_active, paused_reason, updated_at, strategy_type, exchange, coin, interval) VALUES
          ('{BTC}', 1, 1, NULL, '2026-12-25T00:00:00', 'directional', 'binance', 'BTC', '1d'), ('{ETH}', 0, 0, 'manual:check', '2026-12-25T00:00:00', 'directional', 'binance', 'ETH', '1d');
        INSERT INTO deploy_roster VALUES ('{BTC}', 'directional', 0, 'ok', NULL, '추세 위성', '[{{\"role\": \"main\", \"venue\": \"binance\", \"market\": \"spot\"}}]'),
                                         ('{ETH}', 'directional', 0, 'ok', NULL, '추세 위성', '[{{\"role\": \"main\", \"venue\": \"binance\", \"market\": \"spot\"}}]');"));
    for (e, coin) in [(BTC, "BTC"), (ETH, "ETH")] {
        d.json(&format!("data/rust/{e}.spec.json"), json!({"name": e, "strategy": "directional", "coin": coin, "initial_capital": 1000.0, "wallet_key": format!("paper_spot_binance:{e}"), "close_delay": 8.0}));
        d.json(&format!("data/rust/{e}.status.json"), json!({"engine": e, "now": NOW - 10.0, "state": "running", "fault": null, "entry_block": null, "open": [], "notes": [], "judged_at": NOW - 3600.0, "judged_s": 0.5}));
    }
    d
}
fn app(d: &Tmp) -> App {
    let mut c = Ctx::new(d.0.clone(), "http://md".into());
    c.now = Box::new(|| NOW);
    c.up = || None;
    c.web = Box::new(|_, _| Err("no answer".into()));
    c.token = "t0ken".into();
    c.fred_key = String::new();
    c.read_only = false;
    c.model = String::new();
    App::new(c, all())
}
fn get(a: &App, p: &str) -> Value {
    let r = a.handle(&Req { method: "GET".into(), path: p.into(), query: vec![], headers: vec![("host".into(), "dashboard:8000".into())], body: vec![], peer: [127, 0, 0, 1].into() });
    let Body::Bytes(b) = &r.body else { panic!("{p}: not a JSON body") };
    assert_eq!(r.status, 200, "{p}: {}", String::from_utf8_lossy(b));
    serde_json::from_slice(b).unwrap()
}

#[test]
fn the_top_line_counts_the_engines_and_names_a_broken_one() {
    let d = folder("top");
    let t = get(&app(&d), "/api/v2/board/top");
    // capital = the spec's starting 1000 + the ledger's 12.5
    assert_eq!((&t["engines"], &t["bad"], &t["coin_usd"], &t["open_coin"], &t["blocked_24h"], &t["trading"]["trading_state"]), (&json!(2), &json!([]), &json!(1012.5), &json!(1), &json!(0), &json!("ACTIVE")));
    // a fault and a missing status file are both named, with the board label made from the roster group and the engine's coin and bar
    d.json(&format!("data/rust/{BTC}.status.json"), json!({"engine": BTC, "now": NOW - 10.0, "state": "running", "fault": "broken", "open": [{}]}));
    std::fs::remove_file(d.0.join(format!("data/rust/{ETH}.status.json"))).unwrap();
    let t = get(&app(&d), "/api/v2/board/top");
    assert_eq!((&t["engines"], &t["bad"]), (&json!(1), &json!([{"engine": BTC, "label": "추세 위성 BTC 1D", "why": "broken"}, {"engine": ETH, "label": "추세 위성 ETH 1D", "why": "상태 파일이 없음"}])));
}

#[test]
fn the_engine_list_shows_the_example_engines_with_their_state_and_result() {
    let d = folder("list");
    let v = get(&app(&d), "/api/v2/engines");
    let l: Vec<_> = v["engines"].as_array().unwrap().iter().filter(|e| e["engine"].as_str().unwrap().starts_with("directional_"))
        .map(|e| (e["engine"].as_str().unwrap().to_string(), e["label"].as_str().unwrap().to_string(), e["status"].as_str().unwrap().to_string(), e["open"].as_u64().unwrap())).collect();
    assert_eq!(l, [(BTC.into(), "추세 위성 BTC 1D".into(), "active".into(), 1), (ETH.into(), "추세 위성 ETH 1D".into(), "paused".into(), 0)]);
    let btc = v["engines"].as_array().unwrap().iter().find(|e| e["engine"] == BTC).unwrap();
    assert_eq!((&btc["stats"]["n"], &btc["stats"]["pnl_usd"], &btc["stats"]["wins"]), (&json!(1), &json!(12.5), &json!(1)));
    // no engine of another strategy appears from nowhere
    assert!(v["engines"].as_array().unwrap().iter().all(|e| { let n = e["engine"].as_str().unwrap(); n.starts_with("directional_") || n.starts_with("live_judge") || n == "manual" }), "{v}");
}
