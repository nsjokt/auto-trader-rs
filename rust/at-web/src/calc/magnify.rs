//! Magnifier — the price path inside one closed bar (/api/magnify). Real smaller bars when there are any, otherwise an assumed path, and it always says which of the two (#463).
use at_core::fill::py_naive_str;
use serde_json::{json, Value};

/// One bar: start (UTC s) · open · high · low · close.
pub type Ohlc = (i64, f64, f64, f64, f64);

/// sub = (interval of the small bars, small bars oldest first). Small bars outside this bar's time are left out.
pub fn magnify(bar: Ohlc, seconds: i64, sub: (&str, &[Ohlc])) -> Value {
    let iso = |t: i64| py_naive_str(t * 1_000_000).replace(' ', "T");
    let (t0, o, h, l, c) = bar;
    let real: Vec<Value> = sub.1.iter().filter(|s| (t0..t0 + seconds).contains(&s.0)).map(|s| json!({"t": iso(s.0), "o": s.1, "h": s.2, "l": s.3, "c": s.4})).collect();
    if !real.is_empty() {
        return json!({"kind": "candles", "n_subbars": real.len(), "path": real, "fill_resolution": "real_subbar", "source": format!("real_subbar:{}", sub.0)});
    }
    // The assumption: a rising bar dips first and then rises, a falling bar spikes first and then falls
    let (a, z) = if c >= o { (l, h) } else { (h, l) };
    let path: Vec<Value> = [o, a, z, c].iter().zip(0..).map(|(v, k)| json!({"t": iso(t0 + seconds * k / 3), "value": v})).collect();
    json!({"kind": "line", "n_subbars": 0, "path": path, "fill_resolution": "synthetic_intrabar", "source": "synthetic_ohlc"})
}
