//! 돋보기 — 확정 봉 하나 안의 가격 길(/api/magnify). 실제 작은 봉이 있으면 그것을, 없으면 가정한 길을 그리고 어느 쪽인지 반드시 적는다(#463).
use at_core::fill::py_naive_str;
use serde_json::{json, Value};

/// 봉 하나: 시작(UTC 초) · 시 · 고 · 저 · 종.
pub type Ohlc = (i64, f64, f64, f64, f64);

/// sub = (작은 봉의 주기, 작은 봉들 오래된 것부터). 이 봉의 시간 밖에 있는 작은 봉은 뺀다.
pub fn magnify(bar: Ohlc, seconds: i64, sub: (&str, &[Ohlc])) -> Value {
    let iso = |t: i64| py_naive_str(t * 1_000_000).replace(' ', "T");
    let (t0, o, h, l, c) = bar;
    let real: Vec<Value> = sub.1.iter().filter(|s| (t0..t0 + seconds).contains(&s.0)).map(|s| json!({"t": iso(s.0), "o": s.1, "h": s.2, "l": s.3, "c": s.4})).collect();
    if !real.is_empty() {
        return json!({"kind": "candles", "n_subbars": real.len(), "path": real, "fill_resolution": "real_subbar", "source": format!("real_subbar:{}", sub.0)});
    }
    // 오른 봉은 눌렸다가 오르고, 내린 봉은 솟았다가 내린다는 가정
    let (a, z) = if c >= o { (l, h) } else { (h, l) };
    let path: Vec<Value> = [o, a, z, c].iter().zip(0..).map(|(v, k)| json!({"t": iso(t0 + seconds * k / 3), "value": v})).collect();
    json!({"kind": "line", "n_subbars": 0, "path": path, "fill_resolution": "synthetic_intrabar", "source": "synthetic_ohlc"})
}
