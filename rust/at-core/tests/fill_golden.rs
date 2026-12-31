//! Function golden: the same fills as the cases made by Python exchanges/slippage (as operation puts it together, and the plain OrderBookSlippage) in tests/golden/m89/fn/fill.json.
//! Same = number of levels and fully filled or not exactly, floats |difference| ≤ 1e-10 × max(1, |expected|).
use at_core::fill::{orderbook_fill, paper_fill, FillResult, Level, Side};
use serde_json::Value;

fn levels(v: &Value) -> Vec<Level> {
    v.as_array().unwrap().iter().map(|p| Level { price: p[0].as_f64().unwrap(), size: p[1].as_f64().unwrap() }).collect()
}

fn same(g: &FillResult, w: &Value) -> bool {
    let c = |a: f64, k: &str| { let b = w[k].as_f64().unwrap(); (a - b).abs() <= 1e-10 * b.abs().max(1.0) };
    c(g.avg_price, "avg_price") && c(g.filled_quote, "filled_quote") && c(g.filled_base, "filled_base") && c(g.slippage_pct, "slippage_pct")
        && g.levels_consumed as u64 == w["levels_consumed"].as_u64().unwrap() && Some(g.is_full_fill) == w["is_full_fill"].as_bool()
}

#[test]
fn fill_matches_python_golden() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/golden/m89/fn/fill.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("golden file")).unwrap();
    let cases = doc["cases"].as_array().unwrap();
    assert!(cases.len() >= 2000);
    let mut bad = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let (b, a) = (levels(&c["bids"]), levels(&c["asks"]));
        let side = if c["side"] == "buy" { Side::Buy } else { Side::Sell };
        let t = c["target"].as_f64().unwrap();
        let ops = paper_fill(c["symbol"].as_str().unwrap(), &b, &a, c["ts_us"].as_i64().unwrap(), side, t,
                             c["mean_bps"].as_f64().unwrap(), c["jitter_bps"].as_f64().unwrap());
        let plain = orderbook_fill(&b, &a, side, t, 0.0, 0.005);
        if !same(&ops, &c["ops"]) || !same(&plain, &c["plain"]) {
            bad.push(format!("case {i}: operation expected {} · got {ops:?} / default expected {} · got {plain:?}", c["ops"], c["plain"]));
        }
    }
    assert!(bad.is_empty(), "does not match {}/{}:\n{}", bad.len(), cases.len(), bad.iter().take(3).cloned().collect::<Vec<_>>().join("\n"));
}
