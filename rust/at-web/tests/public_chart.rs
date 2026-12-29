//! Chart lines in both shapes. With the private part the averages come from the operating strategy's own functions, which average what there is
//! while the window is still filling; without it they come from at-pine's ta (Pine's ta.* meaning), which gives nothing (null, drawn blank) until the window is full.
//! Once the window is full both give the same line. Expected values are worked by hand from the formula.
use at_web::calc::chart::compute;
use serde_json::{json, Value};

const N: f64 = f64::NAN;      // null in the answer
const DOUBLING: [f64; 5] = [1.0, 2.0, 4.0, 8.0, 16.0];

/// Bars [high, low, close, volume], two hours apart.
fn bars(b: &[[f64; 4]]) -> Value { b.iter().enumerate().map(|(i, x)| json!({"t": i * 7200, "o": x[2], "h": x[0], "l": x[1], "c": x[2], "v": x[3]})).collect() }
fn closes(c: &[f64]) -> Value { bars(&c.iter().map(|c| [*c, *c, *c, 1.0]).collect::<Vec<_>>()) }
fn ask(candles: &Value, kind: &str, p: Value) -> Value {
    let r = compute(&json!({"candles": candles, "indicators": [{"id": "x", "type": kind, "params": p}]}))["results"]["x"].clone();
    assert!(r["error"].is_null(), "{kind}: {r}");
    r["series"].clone()
}
/// The private shape's values, or the public shape's.
fn shape(private: &[f64], public: &[f64]) -> Vec<f64> { if cfg!(private) { private.to_vec() } else { public.to_vec() } }
#[track_caller]
fn near(got: &Value, want: &[f64]) {
    let g: Vec<Option<f64>> = got.as_array().unwrap().iter().map(|x| if x.is_null() { None } else { Some(x.as_f64().expect("a number or null")) }).collect();
    let same = |a: &Option<f64>, b: &f64| match a { None => b.is_nan(), Some(a) => a.is_finite() && (a - b).abs() < 1e-9 * b.abs().max(1.0) };
    assert!(g.len() == want.len() && g.iter().zip(want).all(|(a, b)| same(a, b)), "{g:?}\n≠ {want:?}");
}

#[test]
fn moving_averages_agree_once_the_window_is_full() {
    let c = closes(&DOUBLING);
    near(&ask(&c, "ma", json!({"period": 3, "ma_type": "SMA"}))["value"], &shape(&[1.0, 1.5, 7.0 / 3.0, 14.0 / 3.0, 28.0 / 3.0], &[N, N, 7.0 / 3.0, 14.0 / 3.0, 28.0 / 3.0]));
    // EMA(3), weight 1/2: private starts from the first close; public starts from the first full SMA (7/3) → 8/2 + 7/6 = 31/6 → 16/2 + 31/12 = 127/12
    near(&ask(&c, "ma", json!({"period": 3, "ma_type": "EMA"}))["value"], &shape(&[1.0, 1.5, 2.75, 5.375, 10.6875], &[N, N, 7.0 / 3.0, 31.0 / 6.0, 127.0 / 12.0]));
    // more bars asked for than there are: private averages them all, public has nothing to say
    near(&ask(&c, "ma", json!({"period": 1024, "ma_type": "SMA"}))["value"], &shape(&[1.0, 1.5, 7.0 / 3.0, 3.75, 6.2], &[N; 5]));
}

#[test]
fn bands_use_the_full_window_deviation() {
    let b = ask(&closes(&DOUBLING[..4]), "bb", json!({"period": 3, "std": 1.5}));
    let (mid, sd) = ([7.0 / 3.0, 14.0 / 3.0], [(14.0f64 / 9.0).sqrt(), (56.0f64 / 9.0).sqrt()]);      // deviation divided by n
    let head = |p: [f64; 2]| shape(&[p[0], p[1]], &[N, N]);
    let line = |k: f64| [head([1.0 + k * 0.0, 1.5 + k * 0.5]), vec![mid[0] + k * sd[0], mid[1] + k * sd[1]]].concat();
    near(&b["middle"], &line(0.0));
    near(&b["upper"], &line(1.5));
    near(&b["lower"], &line(-1.5));
}

#[test]
fn true_range_starts_from_the_first_full_window() {
    // true range 2 · 4 · 6 (previous close 12 − low 6) · 1 · 12.5 (high 20 − previous close 7.5); RMA(2) from the mean of the first two = 3
    let b = bars(&[[10.0, 8.0, 9.0, 1.0], [13.0, 9.0, 12.0, 1.0], [11.0, 6.0, 7.0, 1.0], [8.0, 7.0, 7.5, 1.0], [20.0, 18.0, 19.0, 1.0]]);
    near(&ask(&b, "atr", json!({"period": 2}))["value"], &shape(&[2.0, 3.0, 4.5, 2.75, 7.625], &[N, 3.0, 4.5, 2.75, 7.625]));
}

#[test]
fn a_value_is_a_finite_number_or_null_never_made_up() {
    for c in [closes(&[1.0]), closes(&[5.0; 30]), bars(&[[1.0, 1.0, 1.0, 0.0]; 3])] {
        for (kind, p) in [("ma", json!({"period": 3, "ma_type": "SMA"})), ("ma", json!({"period": 3, "ma_type": "EMA"})), ("bb", json!({"period": 3, "std": 2})), ("atr", json!({"period": 3}))] {
            let s = ask(&c, kind, p);
            for (line, v) in s.as_object().unwrap() {
                let v = v.as_array().unwrap();
                assert!(v.iter().all(|x| x.is_null() || x.as_f64().is_some_and(f64::is_finite)), "{kind}.{line}: {v:?}");
                if v.len() >= 3 { assert!(v[2..].iter().all(|x| x.is_number()), "{kind}.{line}: a full window gives a number {v:?}") }
            }
        }
    }
}
