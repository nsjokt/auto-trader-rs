//! 함수 골든: Python core/perf_metrics.from_run 이 낸 사례(tests/golden/m89/fn/perf.json)와 같은 지표.
//! 같음 = 정수·None·오류는 정확히, 실수는 |차| ≤ 1e-10 × max(1, |기댓값|)(연환산이 수만 % 가 되는 짧은 기간 사례 때문에 상대).
use at_core::perf::{from_run, PerfError};
use serde_json::Value;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-10 * b.abs().max(1.0)
}

#[test]
fn perf_matches_python_golden() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/golden/m89/fn/perf.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("golden file")).unwrap();
    let cases = doc["cases"].as_array().unwrap();
    assert!(cases.len() >= 500);
    let mut bad = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let eq: Vec<(i64, f64)> = c["eq"].as_array().unwrap().iter()
            .map(|p| (p[0].as_i64().unwrap(), p[1].as_f64().unwrap())).collect();
        let pnls: Vec<Option<f64>> = c["pnls"].as_array().unwrap().iter().map(|v| v.as_f64()).collect();
        let got = from_run(&eq, &pnls, c["initial"].as_f64().unwrap(), c["final"].as_f64().unwrap());
        let w = &c["out"];
        let ok = match &got {
            Err(PerfError::Overflow) => w == "error",
            Ok(None) => w.is_null(),
            Ok(Some(m)) if w.is_object() => {
                let f = |k: &str| w[k].as_f64().unwrap();
                close(m.cagr, f("cagr")) && close(m.cum_return, f("cum_return")) && close(m.mdd, f("mdd"))
                    && close(m.calmar, f("calmar")) && close(m.sharpe, f("sharpe")) && close(m.sortino, f("sortino"))
                    && close(m.win_rate, f("win_rate")) && close(m.years, f("years")) && close(m.final_capital, f("final_capital"))
                    && m.n_trades as u64 == w["n_trades"].as_u64().unwrap()
            }
            _ => false,
        };
        if !ok {
            bad.push(format!("case {i}: expected {w} · got {got:?}"));
        }
    }
    assert!(bad.is_empty(), "does not match {}/{}:\n{}", bad.len(), cases.len(), bad.iter().take(4).cloned().collect::<Vec<_>>().join("\n"));
}
