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
        INSERT INTO deploy_roster VALUES ('{BTC}', 'directional', 0, 'ok', NULL, 'Trend satellite', '[{{\"role\": \"main\", \"venue\": \"binance\", \"market\": \"spot\"}}]'),
                                         ('{ETH}', 'directional', 0, 'ok', NULL, 'Trend satellite', '[{{\"role\": \"main\", \"venue\": \"binance\", \"market\": \"spot\"}}]');"));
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
    assert_eq!((&t["engines"], &t["bad"]), (&json!(1), &json!([{"engine": BTC, "label": "Trend satellite BTC 1D", "why": "broken"}, {"engine": ETH, "label": "Trend satellite ETH 1D", "why": "no status file"}])));
}

#[test]
fn the_engine_list_shows_the_example_engines_with_their_state_and_result() {
    let d = folder("list");
    let v = get(&app(&d), "/api/v2/engines");
    let l: Vec<_> = v["engines"].as_array().unwrap().iter().filter(|e| e["engine"].as_str().unwrap().starts_with("directional_"))
        .map(|e| (e["engine"].as_str().unwrap().to_string(), e["label"].as_str().unwrap().to_string(), e["status"].as_str().unwrap().to_string(), e["open"].as_u64().unwrap())).collect();
    assert_eq!(l, [(BTC.into(), "Trend satellite BTC 1D".into(), "active".into(), 1), (ETH.into(), "Trend satellite ETH 1D".into(), "paused".into(), 0)]);
    let btc = v["engines"].as_array().unwrap().iter().find(|e| e["engine"] == BTC).unwrap();
    assert_eq!((&btc["stats"]["n"], &btc["stats"]["pnl_usd"], &btc["stats"]["wins"]), (&json!(1), &json!(12.5), &json!(1)));
    // the label is English everywhere; the screen finds the Korean name in the description
    assert_eq!((&btc["group_label"], &btc["about"]["en"][2], &btc["about"]["ko"][2]), (&json!("Trend satellite"), &json!(""), &json!("추세 위성")));
    // no engine of another strategy appears from nowhere
    assert!(v["engines"].as_array().unwrap().iter().all(|e| { let n = e["engine"].as_str().unwrap(); n.starts_with("directional_") || n.starts_with("live_judge") || n == "manual" }), "{v}");
}

fn line(v: &Value, key: &str) -> Option<(String, String)> { v["items"].as_array().unwrap().iter().find(|i| i["key"] == key).map(|i| (i["level"].as_str().unwrap().into(), i["detail"].as_str().unwrap().into())) }
fn said(level: &str, detail: &str) -> Option<(String, String)> { Some((level.into(), detail.into())) }

/// An LLM ledger this copy never ran is no paused engine. One that ran and stopped — any file of it, or only its job's log — keeps its warning.
#[test]
fn a_ledger_that_never_ran_here_is_no_warning() {
    let d = folder("judge");
    let v = get(&app(&d), "/api/v2/ops");
    for e in ["live_judge", "live_judge_us", "live_judge_pos", "live_judge_sns"] { assert_eq!((line(&v, &format!("engine:{e}")), line(&v, &format!("judge:{e}"))), (None, said("gray", "not running here")), "{e}") }
    let list = |d: &Tmp| get(&app(d), "/api/v2/engines")["engines"].as_array().unwrap().iter().find(|e| e["engine"] == "live_judge_us").unwrap()["status"].clone();
    assert_eq!(list(&d), "off");
    let path = d.0.join("data/live_judge_us");
    std::fs::create_dir_all(&path).unwrap();
    assert_eq!(line(&get(&app(&d), "/api/v2/ops"), "engine:live_judge_us"), None);      // an empty folder is no run
    d.json("data/live_judge_us/anchors.txt", json!("rules"));
    assert_eq!((line(&get(&app(&d), "/api/v2/ops"), "engine:live_judge_us"), list(&d)), (None, json!("off")));      // nor is the file every copy of the repository has
    let warned = |d: &Tmp| { assert_eq!((line(&get(&app(d), "/api/v2/ops"), "engine:live_judge_us"), list(d)), (said("yellow", "paused — no reason"), json!("paused"))) };
    d.json("data/live_judge_us/attempts.jsonl", json!({}));
    warned(&d);
    std::fs::remove_dir_all(&path).unwrap();
    std::fs::write(&path, "not a folder").unwrap();      // cannot be read: not the same as nothing there
    assert_eq!(line(&get(&app(&d), "/api/v2/ops"), "engine:live_judge_us").unwrap().0, "yellow");
    std::fs::remove_file(&path).unwrap();
    d.json("logs/scheduler_livejudgeus.log", json!("not saved"));
    warned(&d);
    // the other three stay out of it
    assert_eq!(line(&get(&app(&d), "/api/v2/ops"), "engine:live_judge"), None);
}

/// Until the first trade no wallet is written. After one, after an adjustment or with a position open, an empty list is a problem — and so is a list without its time, an old one, or a ledger nobody can read.
#[test]
fn an_empty_wallet_list_is_normal_only_before_the_first_trade() {
    let d = folder("wallet");
    let check = |d: &Tmp| { let a = app(d); let s = get(&a, "/api/v2/board/safety"); (line(&get(&a, "/api/v2/ops"), "wallets").unwrap().0, s["items"].as_array().unwrap().iter().find(|i| i["text"] == "Wallets match the ledger").unwrap()["ok"].clone()) };
    let (fine, warned) = (("gray".to_string(), json!(true)), ("yellow".to_string(), Value::Null));
    let file = |v: Value| d.json("data/wallet_status.json", v);
    file(json!({"at": NOW - 60.0, "wallets": []}));
    assert_eq!(check(&d), warned, "a closed trade and a position");
    d.sql("DELETE FROM trades");
    assert_eq!(check(&d), warned, "a position");
    d.sql("DELETE FROM open_positions; INSERT INTO trades (engine, symbol, trade_type, pnl_usd) VALUES ('floor_income', 'CASH', 'floor_anchor', 0.0), ('floor_income', 'CASH', 'floor', 0.1)");
    assert_eq!(check(&d), fine, "interest is no trade");
    for v in [json!({"wallets": []}), json!({"at": NOW - 7201.0, "wallets": []}), json!({"at": NOW - 60.0}), json!({"at": NOW - 60.0, "wallets": {}})] { file(v.clone()); assert_eq!(check(&d), warned, "{v}") }
    file(json!({"at": NOW - 60.0, "wallets": []}));
    d.sql("INSERT INTO trades (engine, symbol, trade_type, pnl_usd) VALUES ('x', 'BTC', 'adjustment', -1.0)");
    assert_eq!(check(&d), warned, "an adjustment moved a wallet");
    std::fs::write(d.0.join("data/trades.db"), "not a ledger").unwrap();
    assert_eq!(check(&d), warned, "the ledger cannot be read");
}

/// The board shows a strategy's own name in the chosen language.
#[test]
fn the_names_of_the_strategies_come_with_their_languages() {
    let r = app(&folder("names")).handle(&Req { method: "GET".into(), path: "/api/v2/names".into(), query: vec![], headers: vec![("host".into(), "dashboard:8000".into())], body: vec![], peer: [127, 0, 0, 1].into() });
    let Body::Bytes(b) = &r.body else { panic!("no body") };
    let v: Value = serde_json::from_slice(b).unwrap();
    assert_eq!((r.status, &v["Trend satellite"]), (200, &json!({"ko": "추세 위성"})));      // no "en": the key is the English name
    let named = at_engines::registry::strategies().iter().filter(|s| s.about.iter().any(|a| !a.3.is_empty())).count();
    assert_eq!(v["manual paper orders"], json!({"ko": "수동 모의 주문"}));
    assert_eq!(v.as_object().unwrap().len(), named + 1);      // one without a name of its own is left out, the others are all there
}

/// What the server writes is English, with an operating folder and with an empty one. Korean travels only where the Korean screen reads it: `about.ko`.
#[test]
fn no_answer_of_the_server_holds_korean() {
    fn korean(v: &Value, at: &str, out: &mut Vec<String>) {
        match v {
            Value::String(s) if s.chars().any(|c| ('가'..='힣').contains(&c)) => out.push(format!("{at}: {s}")),
            Value::Array(l) => l.iter().for_each(|x| korean(x, at, out)),
            Value::Object(m) => for (k, x) in m { if k != "ko" || !(at.ends_with(".about") || at.starts_with("/api/v2/names")) { korean(x, &format!("{at}.{k}"), out) } },
            _ => {}
        }
    }
    let (full, empty) = (folder("words"), Tmp::new("nothing"));
    full.json("data/wallet_status.json", json!({"at": NOW - 60.0, "wallets": []}));
    let (mut out, mut read) = (vec![], 0);
    for d in [&full, &empty] {
        let a = app(d);
        let pages = all().iter().flat_map(|l| l.iter()).filter(|r| r.method == "GET" && r.path.starts_with("/api/")).map(|r| r.path.to_string()).filter(|p| !p.contains('{')).collect::<Vec<_>>();
        let panels = at_web::read_board::panels().map(|p| format!("/api/v2/board/{p}"));
        for p in pages.into_iter().chain(panels).chain([format!("/api/v2/engines/{BTC}"), "/api/v2/judge/live_judge".into(), "/api/v2/engines/none".into()]) {
            let r = a.handle(&Req { method: "GET".into(), path: p.clone(), query: vec![], headers: vec![("host".into(), "dashboard:8000".into())], body: vec![], peer: [127, 0, 0, 1].into() });
            let Body::Bytes(b) = &r.body else { continue };
            let Ok(v) = serde_json::from_slice::<Value>(b) else { continue };      // a page, not an answer
            korean(&v, &p, &mut out);
            read += 1;
        }
    }
    assert!(out.is_empty() && read > 60, "{read} answers: {out:#?}");
}

/// The ledger of an instruction file (strategies/<name>.llm.md) shows up by itself once it has a record. Switched off, its record stays readable and it is no fault.
#[test]
fn the_ledger_of_an_instruction_file_is_listed() {
    let d = folder("instruction");
    let e = "live_judge_file_dips";
    let dir = |f: &str| format!("data/{e}/{f}");
    let engine = |d: &Tmp| get(&app(d), "/api/v2/engines")["engines"].as_array().unwrap().iter().find(|x| x["engine"] == e).cloned();
    assert_eq!(engine(&d), None);
    let cycle = "2026-12-25T08:02:00+00:00";
    d.json(&dir("judgments.jsonl"), json!({"cycle": cycle, "status": "ok", "decisions": {"BTC": null}, "failures": {}}));
    d.json(&dir("snapshots.jsonl"), json!({"cycle": cycle, "snapshot": {"market": {}}}));
    d.json(&dir("state.json"), json!({"positions": {}, "realized_usd": 0.0, "flip_realized_usd": 0.0}));
    d.json(&dir("events.jsonl"), json!({"type": "mark", "cycle": cycle}));
    for (cfg, status, seen) in [("mode: paper\nllm_ledgers: [dips]\n", "active", true), ("mode: paper\nllm_ledgers: [other]\n", "off", false), ("mode: paper\n", "off", false)] {
        std::fs::write(d.0.join("config.yaml"), cfg).unwrap();
        let x = engine(&d).unwrap();
        assert_eq!((&x["label"], &x["status"]), (&json!("LLM live decisions — dips (observation)"), &json!(status)), "{cfg}");
        let v = get(&app(&d), "/api/v2/ops");
        assert_eq!(line(&v, &format!("judge:{e}")).map(|l| l.0), seen.then(|| "green".to_string()), "{cfg}");
        assert_eq!(line(&v, &format!("engine:{e}")).is_some(), seen, "{cfg}");
        assert_eq!(get(&app(&d), "/api/v2/board/llm")["judges"].as_array().unwrap().iter().filter(|j| j["engine"] == e).count(), 1, "{cfg}");
    }
}
