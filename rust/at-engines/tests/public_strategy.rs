//! The example strategy (`directional`) end to end — the public copy's own proof that the frame works: config → plans → spec,
//! boot and retire, live entry and exit on bar close, the late-bar rule. Runs the same with or without the private strategies.
mod common;
use at_engines::boot::live;
use at_engines::build_replay;
use at_engines::inputs::replay;
use at_engines::spec::plans;
use at_runtime::direct::Res;
use at_runtime::ledger::Ledger;
use at_runtime::live::{run, Cfg, Time};
use at_runtime::replay::{parse_iso, Ctx, Engine};
use at_runtime::store::BarStore;
use at_runtime::yaml;
use common::root;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const T0: f64 = 1_577_836_800.0;             // 2020-01-01 UTC
const NOW: f64 = 1_798_243_200.0;            // 2026-12-26 00:00 UTC
const BTC: &str = "directional_binance_btc_1d";
const ETH: &str = "directional_binance_eth_1d";

fn read(p: impl AsRef<Path>) -> Value { serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap() }
fn cfg() -> Value { yaml::config(&root().join("config.yaml")).unwrap() }
fn snap() -> PathBuf { root().join("data/snapshots/m89_20261221") }
fn sec(r: &Value, k: &str) -> f64 { parse_iso(r[k].as_str().unwrap()).unwrap() as f64 / 1e6 }

// ── config → plans → spec ──
#[test]
fn the_config_makes_one_engine_per_coin() {
    let p: Vec<(String, f64)> = plans(&cfg()).unwrap().into_iter().filter(|p| p.decl.id == "directional").map(|p| (p.name, p.weight)).collect();
    assert_eq!(p.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), [BTC, ETH]);
    assert!(p.iter().all(|x| x.1 > 0.0 && x.1 < 1.0), "{p:?}");
    // a coin list is config, not code: one coin → one engine
    let mut c = cfg();
    c["directional"]["coins"] = json!(["ETH"]);
    assert_eq!(plans(&c).unwrap().into_iter().filter(|p| p.decl.id == "directional").map(|p| p.name).collect::<Vec<_>>(), [ETH]);
    // a setting the strategy cannot honour is refused, not ignored
    let mut c = cfg();
    c["directional"]["leverage"] = json!(2);
    assert!(replay(&c, &snap(), "directional", T0, T0 + 86_400.0, T0 + 9e7).is_err());
}
#[test]
fn the_replay_spec_from_the_config_is_the_golden_one() {
    let mut want = read(root().join("tests/golden/m89/directional_spec.json"));
    for x in want.as_array_mut().unwrap() { x["close_delay"] = json!(8.0) }      // the golden predates reading bars 8 s after the close (decision 25)
    assert_eq!(replay(&cfg(), &snap(), "directional", T0, T0 + 86_400.0, T0 + 9e7).unwrap(), want);
}

// ── boot and retire ──
fn saved(url: &str) -> Res<Value> {
    Ok(match url {
        "https://fapi.binance.com/fapi/v1/exchangeInfo" => read(root().join("tests/golden/m102/binance_exchange_info.json")),
        "https://www.okx.com/api/v5/public/instruments?instType=SWAP" => read(root().join("tests/golden/m102/okx_swap.json")),
        "https://api.stock.naver.com/marketindex/exchange/FX_USDKRW" => json!({"exchangeInfo": {"reutersCode": "FX_USDKRW", "closePrice": "1,500.00"}}),
        _ => return Err(format!("{url}: not in this test")),
    })
}
struct Env { data: PathBuf }
impl Env {
    fn new(tag: &str) -> Self {
        let data = std::env::temp_dir().join(format!("at_pub_{tag}_{}/data", std::process::id()));
        if data.parent().unwrap().exists() { std::fs::remove_dir_all(data.parent().unwrap()).unwrap() }
        std::fs::create_dir_all(&data).unwrap();
        std::os::unix::fs::symlink(snap().join("maint_tiers.json"), data.join("maint_tiers.json")).unwrap();
        Env { data }
    }
    fn out(&self) -> PathBuf { self.data.join("rust") }
    fn spec(&self, n: &str) -> Value { read(self.out().join(format!("{n}.spec.json"))) }
    fn run(&self, c: &Value) -> (Vec<String>, Vec<String>) { live(c, "paper", &self.data, &self.out(), false, saved, NOW).unwrap() }
    fn db(&self) -> Connection { Connection::open(self.data.join("trades.db")).unwrap() }
    fn control(&self, engine: &str) -> (i64, Option<String>) { self.db().query_row("SELECT active, paused_reason FROM engine_control WHERE engine_name = ?", [engine], |r| Ok((r.get(0)?, r.get(1)?))).unwrap() }
}
impl Drop for Env { fn drop(&mut self) { std::fs::remove_dir_all(self.data.parent().unwrap()).unwrap() } }

#[test]
fn boot_writes_the_spec_and_wallet_and_a_removed_coin_drains_its_position() {
    let e = Env::new("boot");
    assert_eq!(e.run(&cfg()).1, Vec::<String>::new());
    let s = e.spec(BTC);
    assert_eq!((&s["runtime"], &s["coin"], &s["window"], &s["sma_period"]), (&json!("rust"), &json!("BTC"), &Value::Null, &json!(100)));
    assert!(s["insts"]["BTC"]["id"].as_str().unwrap().starts_with("BINANCE:BTCUSDT"), "{s}");
    // the engine opens its own wallet on first start from the spec's amount — boot only writes that amount
    assert_eq!(s["wallet_key"], json!(format!("paper_spot_binance:{BTC}")));
    assert!(s["wallet"]["USDT"].as_f64().unwrap() > 0.0, "{s}");
    assert!(Ledger::open(&e.data.join("trades.db"), &e.data.join("paper_state.db")).unwrap().state(s["wallet_key"].as_str().unwrap()).unwrap().is_none());
    assert_eq!((e.control(BTC), e.control(ETH)), ((1, None), (1, None)));
    // manual orders: their own coins, order rules, wallet and ledger — no strategy has to be on (12-29: the public copy had no manual orders because the spec was borrowed from a strategy it does not have)
    let m = read(e.data.join("manual/manual.spec.json"));
    for c in ["BTC", "ETH"] { assert_eq!((&m["insts"][c]["market"], m["perps"][format!("{c}USDT")]["min_cost"].as_f64().is_some_and(|x| x > 0.0)), (&json!("perp"), true), "{c}: {m}") }
    assert_eq!((&m["wallet"], &m["wallet_key"], &m["limits"]["max_positions_per_strategy"]), (&json!({"USDT": 500.0}), &json!("paper_futures:manual"), &json!(5)));
    at_engines::manual::Manual::from_spec(&m).unwrap();
    assert!(e.data.join("manual/trades.db").exists());
    // an unchanged config writes nothing
    assert_eq!(e.run(&cfg()), (vec![], vec![]));
    // ETH leaves the coin list while it holds a position: it keeps running to close it, then rests
    e.db().execute("INSERT INTO open_positions (position_id, engine, symbol, trade_type, size_usd, opened_at) VALUES ('p', ?1, 'ETH', 'long', 1.0, '2026-12-25T00:00:00')", [ETH]).unwrap();
    let mut c = cfg();
    c["directional"]["coins"] = json!(["BTC"]);
    let (said, bad) = e.run(&c);
    assert_eq!(bad, Vec::<String>::new());
    assert!(said.iter().any(|x| x.contains(ETH)), "{said:?}");
    assert_eq!((&e.spec(ETH)["runtime"], &e.spec(ETH)["window"]), (&json!("rust"), &json!([null, 0.0])));
    assert!(e.control(ETH).1.unwrap().starts_with("drain:"));
    assert_eq!(e.control(BTC), (1, None));
    e.db().execute("DELETE FROM open_positions", []).unwrap();
    e.run(&c);
    assert_eq!(e.spec(ETH)["runtime"], json!("python"));                                             // closed → rests (no longer run by this bot)
    // back in the list → a fresh spec without the closing window
    e.run(&cfg());
    assert_eq!((&e.spec(ETH)["window"], e.control(ETH)), (&Value::Null, (1, None)));
}

// ── live loop on bar close (virtual clock over a golden trade) ──
fn golden_trade() -> (Value, Value) {
    let v = read(root().join("tests/golden/m89/directional_spec.json"));
    let row = std::fs::read_to_string(root().join("tests/golden/m89/directional.jsonl")).unwrap().lines().map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["opened_at"].as_str().is_some_and(|x| x > "2024") && (3_600.0..12.0 * 86_400.0).contains(&(sec(r, "closed_at") - sec(r, "opened_at")))).unwrap();
    (v.as_array().unwrap().iter().find(|s| s["name"] == row["engine"]).unwrap().clone(), row)
}
fn build(spec: &Value) -> (Box<dyn Engine>, Ctx) {
    let (mut e, cx) = build_replay(std::slice::from_ref(spec), &snap()).unwrap();
    (e.remove(0), cx)
}
/// Every bar of every series arrives `by` seconds after its close (the first one on time).
fn delay(cx: &mut Ctx, by: f64) {
    let keys: Vec<_> = cx.stores.keys().cloned().collect();
    assert!(!keys.is_empty());
    for k in keys {
        let s = &cx.stores[&k];
        let b = s.after(i64::MIN, i64::MAX - s.step);
        let t: Vec<i64> = b.iter().map(|x| x.t_ms).collect();
        let ing: Vec<i64> = t.iter().enumerate().map(|(i, x)| x + s.step + if i == 0 { 0 } else { (by * 1e3) as i64 }).collect();
        let c: [Vec<f64>; 5] = std::array::from_fn(|k| b.iter().map(|x| [x.open, x.high, x.low, x.close, x.volume][k]).collect());
        cx.stores.insert(k, BarStore::from_rows(s.step, &t, &ing, [&c[0], &c[1], &c[2], &c[3], &c[4]]).unwrap());
    }
}
fn live_run(tag: &str, spec: &Value, row: &Value, mut e: Box<dyn Engine>, mut cx: Ctx) -> Ctx {
    let dir = std::env::temp_dir().join(format!("pub_live_{tag}_{}", std::process::id()));
    if dir.exists() { std::fs::remove_dir_all(&dir).unwrap() }
    std::fs::create_dir_all(&dir).unwrap();
    cx.ledger = Some((Ledger::open(&dir.join("t.db"), &dir.join("p.db")).unwrap(), spec["wallet_key"].as_str().unwrap().into()));
    let cfg = Cfg { owner: "rust".into(), close_delay: spec["close_delay"].as_f64().unwrap(), tick_s: 5.0, hb_s: 30.0, ttl_s: 60.0, poll_s: 5.0, mine: true, cover: None, px_fail_s: 60.0, hold: None,
                    window: (None, None), spec: None, fire_on_start: false, status: None, end: Some(sec(row, "closed_at") + 86_400.0) };
    let name = e.name().to_string();
    run(e.as_mut(), &mut cx, Time::Sim(sec(row, "opened_at") - 86_400.0), &cfg, &common::stop(), |e, c| { let m = c.restore(&name, "2020-01-01")?; e.resume(c.ledger()?)?; e.restore(&m) }).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    cx
}
/// (symbol, opened, closed) to the hour.
fn hours(t: &[Value]) -> Vec<(String, String, String)> { t.iter().map(|t| (t["symbol"].to_string(), t["opened_at"].as_str().unwrap()[..13].into(), t["closed_at"].as_str().unwrap()[..13].into())).collect() }
/// Seconds after the daily bar's close.
fn after_close(t: &Value) -> f64 { sec(t, "opened_at").rem_euclid(86_400.0) }

#[test]
fn the_live_loop_enters_and_exits_on_bar_close_like_the_golden_trade() {
    let (spec, row) = golden_trade();
    let (e, cx) = build(&spec);
    let cx = live_run("on_time", &spec, &row, e, cx);
    assert_eq!(hours(&cx.trades), hours(std::slice::from_ref(&row)));
    let d = spec["close_delay"].as_f64().unwrap();
    assert!(cx.trades.iter().all(|t| (d..d + 70.0).contains(&after_close(t))), "bought {:?} s after the close", cx.trades.iter().map(after_close).collect::<Vec<_>>());
}
#[test]
fn a_late_bar_gives_the_same_trade_when_it_comes_and_a_missing_bar_buys_nothing() {
    let (spec, row) = golden_trade();
    let (e, mut cx) = build(&spec);
    delay(&mut cx, 600.0);
    let late = live_run("late", &spec, &row, e, cx);
    assert_eq!(hours(&late.trades), hours(std::slice::from_ref(&row)));
    assert!(late.trades.iter().all(|t| (600.0..670.0).contains(&after_close(t))), "{:?}", late.trades.iter().map(after_close).collect::<Vec<_>>());
    assert!(late.notes.iter().any(|n| n.1.contains("judged on a late bar")), "{:?}", late.notes);
    // a bar that never comes (late beyond the run) is not judged — no trade, and the loop keeps going to the end
    let (e, mut cx) = build(&spec);
    delay(&mut cx, 6.5 * 86_400.0);
    let never = live_run("never", &spec, &row, e, cx);
    assert!(never.trades.is_empty() && !never.notes.iter().any(|n| n.1.contains("judged on a late bar")));
}
