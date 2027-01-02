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

// ── strategy files (strategies/) ──
const SAMPLE: &str = "sma_trend";
fn with(id: &str, section: Value, coins: &[&str]) -> Value {
    let mut c = cfg();
    c[id] = section;
    c["isolation"]["sleeves"][id] = json!({"deploy_frac": 1, "wallets": {"binance": {"asset": "USDT", "seed": 1}}});
    for x in coins { c["strategy_weights"][format!("{id}_{}", x.to_lowercase())] = json!(0.01) }
    c
}
fn sample() -> bool { at_engines::plugins::find(SAMPLE).is_some() }      // false = the owner took the sample file out
#[test]
fn a_file_switched_on_runs_next_to_the_others_and_rests_when_switched_off() {
    if !sample() { return }
    let e = Env::new("file_on");
    e.run(&cfg());
    let specs = || { let mut l: Vec<String> = std::fs::read_dir(e.out()).unwrap().map(|x| x.unwrap().file_name().into_string().unwrap()).collect(); l.sort(); l };
    let texts = |l: &[String]| -> Vec<String> { l.iter().map(|f| std::fs::read_to_string(e.out().join(f)).unwrap()).collect() };
    let before = specs();
    let old = texts(&before);
    let on = with(SAMPLE, json!({"enabled": true, "coins": ["BTC", "ETH"]}), &["BTC", "ETH"]);
    let (_, bad) = e.run(&on);
    assert_eq!((bad, texts(&before)), (vec![], old));                                                // nobody else's spec moves
    assert_eq!(specs().len(), before.len() + 2);
    let v = e.spec("sma_trend_binance_btc_1d");
    assert_eq!((&v["strategy"], &v["runtime"], &v["interval"], &v["insts"]["BTC"]["id"], &v["max_position_pct"], &v["catastrophic_sl_pct"], &v["plugin"]["file"]), (&json!(SAMPLE), &json!("rust"), &json!("1d"), &json!("BINANCE:BTCUSDT.SPOT"), &json!(1.0), &json!(0.2), &json!("sma_trend.pine")));
    assert!(v["wallet"]["USDT"].as_f64().unwrap() > 0.0 && v["wallet_key"] == "paper_spot_binance:sma_trend_binance_btc_1d", "{v}");
    assert_eq!((e.control("sma_trend_binance_btc_1d"), e.run(&on)), ((1, None), (vec![], vec![])));
    e.db().execute("INSERT INTO open_positions (position_id, engine, symbol, trade_type, size_usd, opened_at) VALUES ('p', 'sma_trend_binance_eth_1d', 'ETH', 'long', 1.0, '2026-12-25T00:00:00')", []).unwrap();
    assert_eq!(e.run(&cfg()).1, Vec::<String>::new());
    assert_eq!((&e.spec("sma_trend_binance_btc_1d")["runtime"], &e.spec("sma_trend_binance_eth_1d")["runtime"], &e.spec("sma_trend_binance_eth_1d")["window"]), (&json!("python"), &json!("rust"), &json!([null, 0.0])));
}
/// The file is gone from the build but its section is still on: told every time, the others go on, and what it holds keeps an engine that only closes (tests/plugin.rs: at the next bar close).
#[test]
fn a_section_without_its_file_is_told_and_its_holding_is_closed() {
    let e = Env::new("file_gone");
    e.run(&cfg());
    let (gone, idle) = ("lost_file_binance_btc_1d", "lost_file_binance_eth_1d");
    for (n, c) in [(gone, "BTC"), (idle, "ETH")] {
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(e.out().join(format!("directional_binance_{}_1d.spec.json", c.to_lowercase()))).unwrap()).unwrap();
        for (k, x) in [("name", json!(n)), ("strategy", json!("lost_file")), ("plugin", json!({"file": "lost_file.pine", "hash": "aa"}))] { v[k] = x }
        std::fs::write(e.out().join(format!("{n}.spec.json")), v.to_string()).unwrap();
    }
    e.db().execute("INSERT INTO open_positions (position_id, engine, symbol, trade_type, size_usd, opened_at) VALUES ('p', ?1, 'BTC', 'long', 1.0, '2026-12-25T00:00:00')", [gone]).unwrap();
    let on = with("lost_file", json!({"enabled": true, "coins": ["BTC", "ETH"]}), &["BTC", "ETH"]);
    for _ in 0..2 {
        let bad = e.run(&on).1;
        assert!(bad.len() == 1 && bad[0].contains("lost_file") && bad[0].contains("no file in strategies/ is named"), "{bad:?}");
        assert_eq!((&e.spec(gone)["runtime"], &e.spec(gone)["window"], &e.spec(idle)["runtime"], &e.spec(BTC)["runtime"]), (&json!("rust"), &json!([null, 0.0]), &json!("python"), &json!("rust")));
        assert_eq!(at_engines::build_live(&e.spec(gone), Path::new("/no"), "http://127.0.0.1:9", &e.data.join("trades.db")).map(|x| x.0.name().to_string()).unwrap(), gone);
    }
    // switched off, or a switched-on section that is not a strategy at all
    assert_eq!(at_engines::spec::lost(&with("lost_file", json!({"enabled": false}), &[])), Vec::<String>::new());
    assert_eq!(at_engines::spec::lost(&cfg()), Vec::<String>::new());
    // a stock section with a misspelt name is told too
    let mut c = cfg();
    c["equity"]["no_such_rule"] = json!({"enabled": true});
    let bad = at_engines::spec::lost(&c);
    assert!(bad.len() == 1 && bad[0].contains("no_such_rule"), "{bad:?}");
}
/// A wrong section stops that engine alone, and says which key.
#[test]
fn a_section_says_only_what_the_file_does_not() {
    if !sample() { return }
    let e = Env::new("file_keys");
    let ok = json!({"enabled": true, "coins": ["BTC"], "exchange": "binance", "market": "spot", "interval": "1d", "leverage": 1, "max_position_pct": 0.5, "catastrophic_sl_pct": 0.1});
    let only = |c: &Value| -> String { let bad = e.run(c).1; assert!(bad.len() == 1 && bad[0].contains(SAMPLE), "{bad:?}"); bad[0].clone() };
    for (k, v, said) in [("length", json!(50), "are edited in the file"), ("runtime", json!("rust"), "are edited in the file"), ("market", json!("perp"), "the header"), ("interval", json!("4h"), "the header"), ("exchange", json!("okx"), "only binance"), ("leverage", json!(2), "leverage"),
                         ("max_position_pct", json!(1.5), "at most 1"), ("max_position_pct", json!(0), "must be above 0"), ("catastrophic_sl_pct", json!(0), "emergency_stop: false"), ("emergency_stop", json!("off"), "true or false"), ("emergency_stop", json!(0), "true or false"), ("catastrophic_sl_pct", json!("20%"), "must be a number")] {
        let mut s = ok.clone();
        s[k] = v;
        let got = only(&with(SAMPLE, s, &["BTC"]));
        assert!(got.contains(k) && got.contains(said), "{k}: {got}");
        assert!(!e.out().join("sma_trend_binance_btc_1d.spec.json").exists() && e.out().join(format!("{BTC}.spec.json")).exists());
    }
    let mut c = with(SAMPLE, ok.clone(), &["BTC"]);
    c["isolation"]["sleeves"].as_object_mut().unwrap().remove(SAMPLE);
    assert!(only(&c).contains("isolation.sleeves.sma_trend is missing"));
    // no coins, no weight: like every strategy, before anything is written
    for c in [with(SAMPLE, json!({"enabled": true}), &["BTC"]), with(SAMPLE, ok.clone(), &[])] { assert!(live(&c, "paper", &e.data, &e.out(), false, saved, NOW).unwrap_err().contains(SAMPLE)) }
    assert_eq!(e.run(&with(SAMPLE, ok, &["BTC"])).1, Vec::<String>::new());
    let v = e.spec("sma_trend_binance_btc_1d");
    assert_eq!((&v["max_position_pct"], &v["catastrophic_sl_pct"], &v["emergency_stop"]), (&json!(0.5), &json!(0.1), &json!(true)));      // on unless the section says otherwise
    let off = json!({"enabled": true, "coins": ["BTC"], "emergency_stop": false});
    assert_eq!(e.run(&with(SAMPLE, off, &["BTC"])).1, Vec::<String>::new());
    assert_eq!(e.spec("sma_trend_binance_btc_1d")["emergency_stop"], json!(false));
}
/// What no code reads from the strategy table: the program's list of engines (docker-compose.yml) and the collected bars (config/instruments.yaml).
#[test]
fn every_switched_on_engine_is_in_the_compose_list_and_its_bars_are_collected() {
    let f = root().join("docker-compose.yml");
    let compose = f.exists().then(|| std::fs::read_to_string(&f).unwrap());      // the public copy has none; an engine missing from ours is told below
    let list = yaml::config(&root().join("config/instruments.yaml")).unwrap();
    let missing = |c: &Value| -> Vec<String> {
        let mut out = vec![];
        for p in plans(c).unwrap() {
            if compose.as_ref().is_some_and(|c| !c.contains(&format!("/app/data/rust/{}.spec.json", p.name))) { out.push(format!("docker-compose.yml --specs: {}", p.name)) }
            let Some(x) = at_engines::plugins::find(p.decl.id) else { continue };
            let id = format!("BINANCE:{}USDT.{}", p.coin, x.market.to_uppercase());
            if !list["instruments"].as_array().unwrap().iter().any(|i| i["inst_id"] == json!(id) && i["tfs"].as_array().is_some_and(|t| t.contains(&json!(x.interval)))) { out.push(format!("config/instruments.yaml: {id} {}", x.interval)) }
        }
        out
    };
    assert_eq!(missing(&cfg()), Vec::<String>::new());
    if compose.is_some() && sample() { assert_eq!(missing(&with(SAMPLE, json!({"enabled": true, "coins": ["BTC", "NOCOIN"]}), &["BTC", "NOCOIN"])), ["docker-compose.yml --specs: sma_trend_binance_btc_1d", "docker-compose.yml --specs: sma_trend_binance_nocoin_1d", "config/instruments.yaml: BINANCE:NOCOINUSDT.SPOT 1d"]) }
}

/// The demo (compose.demo.yml): the sample files are switched on, every engine the config makes is in its list, and its bars are collected.
#[test]
fn the_demo_trades_the_samples() {
    if !["sma_trend", "pullback", "heikin_run", "band_return", "strong_trend", "line_channel", "pivot_break"].iter().all(|n| at_engines::plugins::find(n).is_some()) { return }      // taken out by the owner
    let mut c = yaml::read(&root().join("config.yaml")).unwrap();
    yaml::merge(&mut c, yaml::read(&root().join("config/demo/samples.yaml")).unwrap(), "").unwrap();
    let p = plans(&c).unwrap();
    let compose = std::fs::read_to_string(root().join("compose.demo.yml")).unwrap();
    let mut listed: Vec<&str> = compose.split("/app/data/rust/").skip(1).filter_map(|x| x.split_once(".spec.json")).map(|x| x.0).collect();
    let mut made: Vec<&str> = p.iter().map(|p| p.name.as_str()).collect();
    listed.sort();
    made.sort();
    assert_eq!(listed, made);
    let lab = compose.split_once("\n  samples:\n").unwrap().1;
    assert!(lab.split("\n\n").next().unwrap().contains("pull_policy: build"), "after an update `run samples` would go on with the old tools: `up --build` leaves a service of a profile out");
    let list = yaml::read(&root().join("config/demo/instruments.yaml")).unwrap();
    for p in &p { let id = format!("BINANCE:{}USDT.SPOT", p.coin); assert!(list["instruments"].as_array().unwrap().iter().any(|i| i["inst_id"] == json!(id) && i["tfs"].as_array().unwrap().contains(&json!(p.interval))), "{id} {}", p.interval) }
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
