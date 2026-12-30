//! The sample strategy file and the hand-written engine of the same rule.
mod common;
use at_engines::build_replay;
use at_runtime::replay::Driver;
use serde_json::{json, Value};

/// The strongest proof: the sample file and the hand-written engine of the same rule, with the same settings on the recorded market, trade the same.
#[test]
fn the_sample_trades_as_the_hand_written_engine() {
    if at_engines::plugins::find("sma_trend").is_none() { assert!(!common::root().join("strategies/sma_trend.pine").exists(), "the file is there and refused: {}", at_engines::plugins::refused("sma_trend")); return }      // taken out by the owner
    let old: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(common::root().join("tests/golden/m89/directional_spec.json")).unwrap()).unwrap();
    let new: Vec<Value> = old.iter().map(|v| { let mut v = v.clone(); v["strategy"] = json!("sma_trend"); v["name"] = json!(v["name"].as_str().unwrap().replace("directional", "sma_trend")); v["plugin"] = json!({}); v }).collect();
    let run = |l: &[Value]| -> Vec<Value> {
        let (mut e, mut cx) = build_replay(l, &common::root().join("data/snapshots/m89_20261221")).unwrap();
        Driver::new(l[0]["close_delay"].as_f64().unwrap()).run(&mut e, &mut cx, 1_577_836_800.0, 1_797_724_800.0).unwrap();
        cx.trades
    };
    let (a, z) = (run(&old), run(&new));
    let key = |t: &Value| [&t["symbol"], &t["opened_at"], &t["closed_at"], &t["metadata"]["side"]].map(|x| x.to_string());
    let only = |x: &[Value], y: &[Value]| -> Vec<String> { x.iter().filter(|t| !y.iter().any(|u| key(u) == key(t))).map(|t| [&t["symbol"], &t["opened_at"], &t["closed_at"], &t["metadata"]["reason"]].map(|x| x.as_str().unwrap()[..x.as_str().unwrap().len().min(16)].to_string()).join(" ")).collect() };
    assert!(a.len() > 80 && a.iter().map(|t| t["symbol"].to_string()).collect::<std::collections::BTreeSet<_>>().len() > 1, "{}", a.len());
    // Two known differences, both at the very start of the history: the hand-written engine waits for two bars more than the average needs (it buys on 08-31, the file on 08-29, so the emergency stop hangs a little elsewhere),
    // and after an emergency stop it buys back at the next close above the average, while the file still thinks it holds (no late entries).
    assert_eq!(only(&a, &z), ["BTC 2020-08-31T00:00 2020-09-04T00:00 sma_exit", "ETH 2020-08-31T00:00 2020-09-05T12:34 catastrophic_sl", "ETH 2020-09-06T00:00 2020-09-24T00:00 sma_exit"]);
    assert_eq!(only(&z, &a), ["BTC 2020-08-29T00:00 2020-09-04T00:00 signal", "ETH 2020-08-29T00:00 2020-09-05T18:53 catastrophic_sl"]);
}
