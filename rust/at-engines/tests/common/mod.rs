//! Trade golden comparison (shared by the replay golden tests): 고정 스냅샷 m89_20261221, 2020-01-01 ~ 2026-12-20 재생 = tests/golden/m89/<이름>.jsonl(원장 열 그대로).
#![allow(dead_code)]                       // 시험 파일마다 쓰는 것이 다르다
use at_engines::build_replay;
use at_runtime::replay::{mask_ids, Driver};
use serde_json::Value;
use std::path::PathBuf;
mod stop;
#[allow(unused_imports)]
pub use stop::stop;

pub fn root() -> PathBuf { PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")) }

/// 첫 차이(없으면 None). 실수는 1e-12(1보다 크면 상대) 까지 같은 값 — 적는 금액을 '주문한 금액'에서 '수량 × 체결가'로 바꾸면(12-25) 같은 수의 마지막 자리만 달라진다.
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
            let (u, v) = (u.as_f64().unwrap(), v.as_f64().unwrap());      // 정수·실수 표기 차이(1 vs 1.0)는 같은 값
            if (u - v).abs() <= 1e-12 * u.abs().max(v.abs()).max(1.0) { None } else { Some(format!("{}: {u} vs {v}", path.trim_end_matches('.'))) }
        }
        _ => if a == b { None } else { Some(format!("{}: {a} vs {b}", path.trim_end_matches('.'))) },
    }
}

pub fn replay_equals_golden(name: &str) { replay_specs_equal_golden(&[name], name) }

/// 명세 여럿(한 계좌) → 골든 하나. 끝에 남은 보유도 대조한다.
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
    // 거래를 일부러 바꿨을 때(사용자 결정): GOLDEN_OUT=<폴더> 로 새 거래표를 적고, 달라진 거래가 까닭과 맞는지 본 뒤 골든에 덮는다
    if let Ok(d) = std::env::var("GOLDEN_OUT") {
        let held: serde_json::Map<String, Value> = open.iter().map(|r| (r["symbol"].as_str().unwrap().into(), r["engine"].clone())).collect();
        let end = serde_json::json!({"open": held, "open_rows": open});
        std::fs::write(PathBuf::from(d).join(format!("{name}.jsonl")), got.iter().chain([&end]).map(|r| format!("{r}\n")).collect::<String>()).unwrap();
    }
    assert!(bad.is_empty(), "does not match {}:\n{}", bad.len(), bad.iter().take(8).cloned().collect::<Vec<_>>().join("\n"));
}
