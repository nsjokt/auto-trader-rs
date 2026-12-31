//! Trade golden comparison (shared by the replay golden tests): fixed snapshot m89_20261221, replayed 2020-01-01 to 2026-12-20 = tests/golden/m89/<name>.jsonl (the ledger columns as they are).
#![allow(dead_code)]                       // each test file uses other parts
use at_engines::build_replay;
use at_runtime::replay::{mask_ids, Driver};
use serde_json::Value;
use std::path::PathBuf;
mod stop;
#[allow(unused_imports)]
pub use stop::stop;

pub fn root() -> PathBuf { PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")) }

/// The first difference (None when there is none). Real numbers count as equal to within 1e-12 (relative above 1) — writing the amount as 'quantity × fill price' instead of 'the amount ordered' (12-25) changes only the last digit of the same number.
fn walk(a: &Value, b: &Value, path: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                match (x.get(k), y.get(k)) {
                    (Some(u), Some(v)) => if let Some(d) = walk(u, v, &format!("{path}{k}.")) { return Some(d) },
                    _ => return Some(format!("{path}{k}: {:?} vs {:?}", x.get(k), y.get(k))),
                }
            }
            None
        }
        (Value::Number(u), Value::Number(v)) => {
            let (u, v) = (u.as_f64().unwrap(), v.as_f64().unwrap());      // written as an integer or a real number (1 vs 1.0) = the same value
            if (u - v).abs() <= 1e-12 * u.abs().max(v.abs()).max(1.0) { None } else { Some(format!("{}: {u} vs {v}", path.trim_end_matches('.'))) }
        }
        _ => if a == b { None } else { Some(format!("{}: {a} vs {b}", path.trim_end_matches('.'))) },
    }
}

pub fn replay_equals_golden(name: &str) { replay_specs_equal_golden(&[name], name) }

/// Several specs (one account) → one golden. What is still held at the end is compared as well.
pub fn replay_specs_equal_golden(specs: &[&str], name: &str) {
    let specs: Vec<Value> = specs.iter().flat_map(|n| match serde_json::from_str(&std::fs::read_to_string(root().join(format!("tests/golden/m89/{n}_spec.json"))).unwrap()).unwrap() { Value::Array(v) => v, one => vec![one] }).collect();
    let mut want: Vec<Value> = std::fs::read_to_string(root().join(format!("tests/golden/m89/{name}.jsonl"))).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let left = want.pop().unwrap()["open_rows"].clone();
    let (mut engines, mut cx) = build_replay(&specs, &root().join("data/snapshots/m89_20261221")).expect("replay setup");
    let t = std::time::Instant::now();
    Driver::new(specs[0]["close_delay"].as_f64().unwrap()).run(&mut engines, &mut cx, 1_577_836_800.0, 1_797_724_800.0).expect("replay");      // 2020-01-01, 2026-12-20 UTC
    println!("replay {:.2} s · {} trades", t.elapsed().as_secs_f64(), cx.trades.len());
    let mut got = cx.trades.clone();
    got.iter_mut().for_each(mask_ids);
    got.sort_by_key(|r| (r["closed_at"].to_string(), r["opened_at"].to_string(), r["engine"].to_string(), r["symbol"].to_string()));
    let mut bad = vec![];
    if got.len() != want.len() { bad.push(format!("rows {} vs expected {}", got.len(), want.len())) }
    for (i, (g, w)) in got.iter().zip(&want).enumerate() { if let Some(d) = walk(g, w, "") { bad.push(format!("row {} {d}", i + 1)) } }
    let mut open: Vec<Value> = engines.iter().flat_map(|e| e.open_rows()).collect();
    open.sort_by_key(|r| ["opened_at", "engine", "symbol"].map(|k| r[k].to_string()));
    if let Some(d) = (open.len() != left.as_array().unwrap().len()).then(|| format!("{open:?} vs {left}")).or_else(|| open.iter().zip(left.as_array().unwrap()).find_map(|(a, b)| walk(a, b, "not closed: "))) { bad.push(d) }
    // when trades were changed on purpose (user decision): write the new trade table with GOLDEN_OUT=<folder>, check that the changed trades fit the reason, then copy it over the golden
    if let Ok(d) = std::env::var("GOLDEN_OUT") {
        let held: serde_json::Map<String, Value> = open.iter().map(|r| (r["symbol"].as_str().unwrap().into(), r["engine"].clone())).collect();
        let end = serde_json::json!({"open": held, "open_rows": open});
        std::fs::write(PathBuf::from(d).join(format!("{name}.jsonl")), got.iter().chain([&end]).map(|r| format!("{r}\n")).collect::<String>()).unwrap();
    }
    assert!(bad.is_empty(), "does not match {}:\n{}", bad.len(), bad.iter().take(8).cloned().collect::<Vec<_>>().join("\n"));
}
