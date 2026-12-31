//! Function golden: case by case the same decision as Python core/exec/guard.py (tests/golden/m89/fn/guard.json).
//! Same = reason and bankrupt exactly, price and trail peak |difference| ≤ 1e-10 (design §8).
use at_core::guard::{evaluate_minute, evaluate_tick, Bar, GuardError, Pos, Side};
use serde_json::Value;

const TOL: f64 = 1e-10;

fn opt(v: &Value) -> Option<f64> {
    v.as_f64()
}

fn pos(v: &Value) -> Pos {
    Pos {
        side: if v["side"] == "long" { Side::Long } else { Side::Short },
        entry: v["entry"].as_f64().unwrap(),
        stop: opt(&v["stop"]),
        take_profit: opt(&v["take_profit"]),
        liq_price: opt(&v["liq_price"]),
        trail_pct: opt(&v["trail_pct"]),
        trail_peak: opt(&v["trail_peak"]),
        entered_at: opt(&v["entered_at"]),
        leverage: v["leverage"].as_f64().unwrap(),
    }
}

fn bar(v: &Value) -> Bar {
    Bar { t: v["t"].as_f64().unwrap(), o: v["o"].as_f64().unwrap(), h: v["h"].as_f64().unwrap(),
          l: v["l"].as_f64().unwrap(), c: v["c"].as_f64().unwrap() }
}

fn close(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => (x - y).abs() <= TOL,
        _ => false,
    }
}

#[test]
fn guard_matches_python_golden() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/golden/m89/fn/guard.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("golden file")).unwrap();
    let cases = doc["cases"].as_array().unwrap();
    assert!(cases.len() >= 5000, "number of cases {}", cases.len());
    let mut bad = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let mut p = pos(&c["pos"]);
        let got: Result<Option<(String, f64, bool)>, GuardError> = if c["kind"] == "tick" {
            Ok(evaluate_tick(&mut p, c["price"].as_f64().unwrap()).map(|e| (e.reason.as_str().to_string(), e.price, e.bankrupt)))
        } else {
            let m = if c["mark"].is_null() { None } else { Some(bar(&c["mark"])) };
            evaluate_minute(&mut p, &bar(&c["bar"]), m.as_ref()).map(|o| o.map(|e| (e.reason.as_str().to_string(), e.price, e.bankrupt)))
        };
        let want = &c["out"];
        let ok = match (&got, want) {
            (Err(GuardError::MarkRequired), w) => w == "error",
            (Ok(None), w) => w.is_null(),
            (Ok(Some((r, px, bk))), w) if w.is_object() => {
                w["reason"] == r.as_str() && (w["price"].as_f64().unwrap() - px).abs() <= TOL && w["bankrupt"].as_bool() == Some(*bk)
            }
            _ => false,
        } && (c["out"].is_object() || c["out"] == "error" || close(p.trail_peak, opt(&c["peak_after"])));
        if !ok {
            bad.push(format!("case {i}: expected {want} · got {got:?} · anchor {:?} vs {}", p.trail_peak, c["peak_after"]));
        }
    }
    assert!(bad.is_empty(), "does not match {}/{}:\n{}", bad.len(), cases.len(), bad.iter().take(5).cloned().collect::<Vec<_>>().join("\n"));
}
