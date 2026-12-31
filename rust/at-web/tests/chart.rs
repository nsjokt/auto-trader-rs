//! Chart indicators — the right answers are computed by hand from the formulas (not compared with the old Python).
use at_web::calc::chart::compute;
use serde_json::{json, Map, Value};

/// Bars [high, low, close, volume] — times from 0 on, 2 hours apart.
fn bars(b: &[[f64; 4]]) -> Value { b.iter().enumerate().map(|(i, x)| json!({"t": i * 7200, "o": x[2], "h": x[0], "l": x[1], "c": x[2], "v": x[3]})).collect() }
fn closes(c: &[f64]) -> Value { bars(&c.iter().map(|c| [*c, *c, *c, 1.0]).collect::<Vec<_>>()) }
fn one(candles: &Value, kind: &str, p: Value) -> Value { compute(&json!({"candles": candles, "indicators": [{"id": "x", "type": kind, "params": p}]}))["results"]["x"].clone() }
fn ask(candles: &Value, kind: &str, p: Value) -> Value { let r = one(candles, kind, p); assert!(r["error"].is_null(), "{kind}: {r}"); r["series"].clone() }
#[track_caller]
fn near(got: &Value, want: &[f64]) {
    let g: Vec<f64> = got.as_array().unwrap().iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect();
    assert!(g.len() == want.len() && g.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9 * b.abs().max(1.0)), "{g:?}\n≠ {want:?}");
}

const DOUBLING: [f64; 5] = [1.0, 2.0, 4.0, 8.0, 16.0];

#[test]
#[cfg(private)]      // warm-up = the operating strategy's own functions; the public shape (Pine ta) is in public_chart.rs
fn moving_averages_by_hand() {
    let c = closes(&DOUBLING);
    near(&ask(&c, "ma", json!({"period": 3, "ma_type": "SMA"}))["value"], &[1.0, 1.5, 7.0 / 3.0, 14.0 / 3.0, 28.0 / 3.0]);
    near(&ask(&c, "ma", json!({"period": 3, "ma_type": "EMA"}))["value"], &[1.0, 1.5, 2.75, 5.375, 10.6875]);
    // HMA(4) = WMA2(2·WMA2 − WMA4): 2·WMA2 − WMA4 = 1, 5/3, 23/6, 8.4333…, 16.8666…
    near(&ask(&c, "ma", json!({"period": 4, "ma_type": "HMA"}))["value"], &[1.0, 13.0 / 9.0, 28.0 / 9.0, 6.9, 126.5 / 9.0]);
    assert_eq!(ask(&c, "ma", json!({"period": 1, "ma_type": "HMA"}))["value"], json!(DOUBLING));
}

#[test]
#[cfg(private)]      // warm-up = the operating strategy's own functions; the public shape (Pine ta) is in public_chart.rs
fn macd_by_hand() {
    let m = ask(&closes(&[1.0, 2.0, 4.0]), "macd", json!({"fast": 2, "slow": 4, "signal": 3}));      // coefficients 2/3 · 0.4 · 0.5
    let line = [0.0, 5.0 / 3.0 - 1.4, 29.0 / 9.0 - 2.44];
    let sig = [0.0, line[1] / 2.0, line[1] / 4.0 + line[2] / 2.0];
    near(&m["macd"], &line);
    near(&m["signal"], &sig);
    near(&m["hist"], &[0.0, line[1] - sig[1], line[2] - sig[2]]);
}

#[test]
#[cfg(private)]      // warm-up = the operating strategy's own functions; the public shape (Pine ta) is in public_chart.rs
fn bands_and_channel_by_hand() {
    let b = ask(&closes(&DOUBLING[..4]), "bb", json!({"period": 3, "std": 1.5}));
    let (mid, sd) = ([1.0, 1.5, 7.0 / 3.0, 14.0 / 3.0], [0.0, 0.5, (14.0f64 / 9.0).sqrt(), (56.0f64 / 9.0).sqrt()]);      // standard deviation divided by n
    near(&b["middle"], &mid);
    near(&b["upper"], &[0, 1, 2, 3].map(|i| mid[i] + 1.5 * sd[i]));
    near(&b["lower"], &[0, 1, 2, 3].map(|i| mid[i] - 1.5 * sd[i]));
    let d = ask(&bars(&[[5.0, 1.0, 3.0, 1.0], [9.0, 2.0, 3.0, 1.0], [4.0, 3.0, 3.0, 1.0], [6.0, 2.5, 3.0, 1.0], [5.0, 4.0, 4.5, 1.0]]), "dc", json!({"period": 3}));
    near(&d["upper"], &[5.0, 9.0, 9.0, 9.0, 6.0]);
    near(&d["lower"], &[1.0, 1.0, 1.0, 2.0, 2.5]);
}

#[test]
#[cfg(private)]      // warm-up = the operating strategy's own functions; the public shape (Pine ta) is in public_chart.rs
fn answer_has_the_shape_the_screen_reads() {
    let c = closes(&DOUBLING);
    let a = compute(&json!({"candles": c, "indicators": [{"id": "ma1", "type": "ma", "params": {"period": 2, "ma_type": "SMA"}}, {"id": "no", "type": "ichimoku", "params": {}}, {"id": "ma2", "type": "ma", "params": {"period": 0, "ma_type": "SMA"}}]}));
    assert_eq!((&a["n_candles"], a["results"].as_object().unwrap().len()), (&json!(5), 3));
    assert_eq!(a["results"]["ma1"], json!({"type": "ma", "params": {"period": 2, "ma_type": "SMA"}, "series": {"value": [1.0, 1.5, 3.0, 6.0, 12.0]}}));
    assert!(a["results"]["no"]["error"].is_string() && a["results"]["ma2"]["error"].is_string() && a["results"]["no"]["type"] == "ichimoku");      // one fails and the rest still come
    for none in [json!({}), json!({"candles": [], "indicators": []}), json!({"candles": null})] { assert_eq!(compute(&none), json!({"error": "no candles", "results": {}})) }
    for (k, bad) in [("h", json!(null)), ("l", json!("x")), ("c", json!(null))] {      // a bar with a missing value = an error, nothing made up
        let mut x = c.clone();
        x[2][k] = bad;
        assert!(compute(&json!({"candles": x, "indicators": []}))["error"].is_string(), "{k}");
    }
}

#[test]
#[cfg(private)]      // warm-up = the operating strategy's own functions; the public shape (Pine ta) is in public_chart.rs
fn periods_outside_the_range_are_refused_not_guessed() {
    let c = closes(&DOUBLING);
    for p in [json!(0), json!(-3), json!(0.9), json!(1025), json!("columns"), json!("nan"), json!([1])] {
        assert!(one(&c, "ma", json!({"period": p, "ma_type": "EMA"}))["error"].is_string(), "{p}");
    }
    assert!(one(&c, "ma", json!({"period": 3, "ma_type": "WMA"}))["error"].is_string() && one(&c, "bb", json!({"period": 3, "std": "inf"}))["error"].is_string());
    let want = ask(&c, "ma", json!({"period": 3, "ma_type": "SMA"}));
    for p in [json!("3"), json!(3.9)] { assert_eq!(ask(&c, "ma", json!({"period": p, "ma_type": "SMA"})), want) }
    near(&ask(&c, "ma", json!({"period": 1024, "ma_type": "SMA"}))["value"], &[1.0, 1.5, 7.0 / 3.0, 3.75, 6.2]);      // with fewer bars than the period, the mean of those there are
}

#[test]
fn oscillators_by_hand() {
    // Changes +2 −1 +3 −1, period 2: mean rise/fall = 1/0.5 · 2/0.25 · 1/0.625
    near(&ask(&closes(&[10.0, 12.0, 11.0, 14.0, 13.0]), "rsi", json!({"period": 2}))["value"], &[50.0, 50.0, 100.0 - 100.0 / 3.0, 100.0 - 100.0 / 9.0, 100.0 - 100.0 / 2.6]);
    let b = bars(&[[10.0, 5.0, 6.0, 1.0], [12.0, 6.0, 9.0, 1.0], [11.0, 7.0, 8.0, 1.0], [14.0, 8.0, 14.0, 1.0]]);
    let raw = [50.0, 400.0 / 7.0, 100.0 / 3.0, 100.0];      // low~high of 2 bars = 5~12 · 6~12 · 7~14
    near(&ask(&b, "willr", json!({"period": 2}))["value"], &[-50.0, raw[1] - 100.0, raw[2] - 100.0, 0.0]);
    let k = [50.0, (50.0 + raw[1]) / 2.0, (raw[1] + raw[2]) / 2.0, (raw[2] + 100.0) / 2.0];
    let s = ask(&b, "stoch", json!({"k": 2, "smooth": 2, "d": 3}));
    near(&s["k"], &k);
    near(&s["d"], &[50.0, 50.0, (k[0] + k[1] + k[2]) / 3.0, (k[1] + k[2] + k[3]) / 3.0]);
    near(&ask(&b, "stoch", json!({"k": 2, "smooth": 1, "d": 1}))["d"], &raw);
    // (high+low+close)/3 = 7 · 9 · 26/3 · 12, period 3
    near(&ask(&b, "cci", json!({"period": 3}))["value"], &[0.0, 0.0, (26.0 / 3.0 - 74.0 / 9.0) / (0.015 * 22.0 / 27.0), 100.0]);
}

#[test]
#[cfg(private)]      // warm-up = the operating strategy's own functions; the public shape (Pine ta) is in public_chart.rs
fn true_range_counts_gaps_and_the_first_bar() {
    let b = bars(&[[10.0, 8.0, 9.0, 1.0], [13.0, 9.0, 12.0, 1.0], [11.0, 6.0, 7.0, 1.0], [8.0, 7.0, 7.5, 1.0], [20.0, 18.0, 19.0, 1.0]]);
    near(&ask(&b, "atr", json!({"period": 2}))["value"], &[2.0, 3.0, 4.5, 2.75, 7.625]);      // true ranges 2 · 4 · 6 (last close 12 − low 6) · 1 · 12.5 (high 20 − last close 7.5)
}

#[test]
fn volume_indicators_by_hand() {
    let flow = |tp: &[f64], v: &[f64]| bars(&tp.iter().zip(v).map(|(p, v)| [*p, *p, *p, *v]).collect::<Vec<_>>());
    near(&ask(&flow(&[10.0, 11.0, 11.0, 9.0], &[5.0, 3.0, 4.0, 2.0]), "obv", json!({}))["value"], &[5.0, 8.0, 8.0, 6.0]);
    near(&ask(&flow(&[1.0, 2.0, 4.0, 5.0], &[1.0, 3.0, 0.0, 0.0]), "vwap", json!({"period": 2}))["value"], &[1.0, 1.75, 2.0, 5.0]);      // when the volume of the window is 0, that bar's own value
    near(&ask(&flow(&[10.0, 12.0, 11.0, 11.0, 13.0], &[1.0, 2.0, 3.0, 4.0, 1.0]), "mfi", json!({"period": 2}))["value"], &[50.0, 50.0, 100.0 * 24.0 / 57.0, 0.0, 100.0]);
    near(&ask(&bars(&[[12.0, 6.0, 9.0, 2.0], [9.0, 3.0, 3.0, 1.0]]), "vwap", json!({"period": 5}))["value"], &[9.0, (18.0 + 5.0) / 3.0]);      // (high+low+close)/3, not the close
}

#[test]
#[cfg(private)]      // warm-up = the operating strategy's own functions; the public shape (Pine ta) is in public_chart.rs
fn trend_lines_by_hand() {
    let b = bars(&[[10.0, 8.0, 9.0, 1.0], [12.0, 9.0, 11.0, 1.0], [13.0, 11.0, 12.0, 1.0], [15.0, 12.5, 14.0, 1.0], [14.0, 5.0, 6.0, 1.0]]);
    near(&ask(&b, "psar", json!({"start": 0.2, "inc": 0.1, "max": 0.35}))["value"], &[8.0, 8.0, 9.0, 10.4, 5.0]);      // last bar: 12.01 is pushed back to the low 5 (it does not flip)
    let b = bars(&[[10.0, 8.0, 9.0, 1.0], [12.0, 9.0, 11.0, 1.0], [13.0, 10.0, 10.5, 1.0], [12.0, 7.0, 8.0, 1.0], [14.0, 9.0, 13.0, 1.0]]);
    let a = ask(&b, "adx", json!({"period": 2}));      // true ranges (0) 3 3 5 6 · +DM 2 1 0 2 · −DM 0 0 3 0
    near(&a["pdi"], &[0.0, 100.0 / 1.5, 100.0 / 2.25, 50.0 / 3.625, 125.0 / 4.8125]);
    near(&a["ndi"], &[0.0, 0.0, 0.0, 150.0 / 3.625, 75.0 / 4.8125]);
    near(&a["adx"], &[0.0, 50.0, 75.0, 62.5, 43.75]);
    let b = bars(&[[10.0, 8.0, 9.0, 1.0], [11.0, 9.0, 10.0, 1.0], [14.0, 11.0, 13.5, 1.0], [13.0, 10.0, 12.0, 1.0], [11.0, 8.0, 9.0, 1.0]]);
    near(&ask(&b, "supertrend", json!({"period": 2, "multiplier": 1}))["value"], &[11.0, 11.0, 9.5, 9.5, 13.125]);      // at the bar that passes the upper band to the lower band, at the one that breaks the lower band back to the upper
}

/// n unbroken 2h bars (shifted by 5 bars so that they do not start at a day's edge).
fn waves(n: usize) -> Vec<(f64, f64, f64, f64)> {
    (0..n).map(|i| { let x = i as f64; let c = 100.0 + 3.0 * (x / 7.0).sin() + (x * 1.7).cos(); (((i + 5) * 7200) as f64, c + 0.5 + 0.3 * (x * 0.9).sin(), c - 0.4 - 0.2 * (x * 1.3).cos(), c) }).collect()
}
fn xr(b: &[(f64, f64, f64, f64)]) -> (Vec<Option<f64>>, Vec<Option<f64>>) {
    let s = ask(&b.iter().map(|b| json!({"t": b.0, "h": b.1, "l": b.2, "c": b.3})).collect(), "xrange", json!({}));
    let v = |k: &str| s[k].as_array().unwrap().iter().map(Value::as_f64).collect();
    (v("fcst"), v("real"))
}

#[test]
fn expected_range_is_the_measured_formula() {
    let b = waves(200);
    let (f, real) = xr(&b);
    let w = |i: usize| b[i].1.max(b[i - 1].3) / b[i].2.min(b[i - 1].3) - 1.0;
    assert!(f[..85].iter().all(Option::is_none) && f[85..].iter().all(Option::is_some) && real[0].is_none());      // from the bar after 84 ranges have come together
    let i = 130;      // the 135th two-hour bar = 06:00 (UTC)
    let avg = |k: usize| (i - k..i).map(w).sum::<f64>() / k as f64;
    let want = 100.0 * (-0.0302 + 0.3109 * avg(1).ln() + 0.4435 * avg(12).ln() + 0.2324 * avg(84).ln() - 0.2149).exp();
    assert!((f[i].unwrap() - want).abs() < 1e-9 && (real[i].unwrap() - 100.0 * w(i)).abs() < 1e-9, "{:?} {want}", f[i]);
    let mut own = b.clone();
    (own[150].1, own[150].2, own[150].3) = (200.0, 50.0, 130.0);
    let g = xr(&own).0;
    assert!(g[..=150] == f[..=150] && g[151] > f[151]);      // that bar does not look at its own range
}

#[test]
fn expected_range_is_silent_where_it_was_not_measured() {
    let mut gap = waves(210);
    for x in &mut gap[120..] { x.0 += 7200.0 }      // one bar is missing
    let (f, real) = xr(&gap);
    assert!(f[119].is_some() && f[120..205].iter().all(Option::is_none) && f[205].is_some() && real[120].is_none() && real[121].is_some());
    let mut flat = waves(200);
    (flat[140].1, flat[140].2, flat[140].3) = (flat[139].3, flat[139].3, flat[139].3);      // no trades, so the range is 0
    assert!(xr(&flat).0[140].is_some() && xr(&flat).0[141..].iter().all(Option::is_none));
    for step in [0.5, 2.0, 12.0] { assert!(xr(&waves(200).iter().map(|b| (b.0 * step, b.1, b.2, b.3)).collect::<Vec<_>>()).0.iter().all(Option::is_none), "{step}") }
    assert!(xr(&waves(200).iter().map(|b| (b.0 + 3600.0, b.1, b.2, b.3)).collect::<Vec<_>>()).0.iter().all(Option::is_none));      // 2h bars that start at odd hours
    let day: Value = waves(200).iter().map(|b| json!({"t": "2026-12-01", "h": b.1, "l": b.2, "c": b.3})).collect();
    assert!(ask(&day, "xrange", json!({}))["real"].as_array().unwrap().iter().all(Value::is_null));
}

/// Every request the screen sends — read from _serverSpecs of chart_view.js. (type, parameter name → a usual value)
fn asked_by_the_screen() -> Vec<(String, Map<String, Value>)> {
    let usual = json!({"period": 14, "ma_type": "HMA", "std": 2, "start": 0.2, "inc": 0.06, "max": 0.55, "multiplier": 3, "fast": 12, "slow": 26, "signal": 9, "k": 14, "smooth": 3, "d": 3});
    let between = |s: &'static str, a: &str, b: &str| s.split_once(a).unwrap().1.split_once(b).unwrap().0;
    include_str!("../../../dashboard/chart_view.js").lines().filter(|l| l.contains("s.push({ id:")).map(|l| {
        (between(l, "type: '", "'").into(), between(l, "params: {", "}").split(',').filter_map(|p| Some(p.split_once(':')?.0.trim())).map(|p| (p.into(), usual[p].clone())).collect())
    }).collect()
}

#[test]
fn every_request_of_the_screen_is_answered_and_every_parameter_is_read() {
    let (c, all) = (closes(&DOUBLING), asked_by_the_screen());
    assert!(all.len() == 18, "{all:?}");
    for (kind, params) in &all {
        ask(&c, kind, json!(params));
        for p in params.keys() {
            let mut bad = params.clone();
            bad.insert(p.clone(), json!("x"));
            assert!(one(&c, kind, json!(bad))["error"].is_string(), "{kind}.{p} is not read");
            bad.remove(p);
            assert!(one(&c, kind, json!(bad))["error"].is_string(), "{kind}.{p} is not there, yet it made one up");
        }
    }
}

#[test]
#[cfg(private)]      // warm-up = the operating strategy's own functions; the public shape (Pine ta) is in public_chart.rs
fn short_flat_and_silent_markets_give_finite_values() {
    let kinds = asked_by_the_screen();
    for n in [1, 2, 13, 14, 15, 40, 41] {      // fewer bars than the period · exactly as many (14 bars for RSI) · one more
        for (candles, name) in [(closes(&vec![0.1; n]), "all the same value"), ((0..n).map(|i| json!({"t": i, "h": 3.0 + i as f64, "l": 1.0 + i as f64, "c": 2.0 + i as f64, "v": 0})).collect(), "no trades")] {
            for (kind, params) in kinds.iter().filter(|k| k.0 != "xrange") {
                for (line, v) in ask(&candles, kind, json!(params)).as_object().unwrap() {
                    let v = v.as_array().unwrap();
                    assert!(v.len() == n && v.iter().all(Value::is_number), "{kind}.{line} {name} {n} bars: {v:?}");
                }
            }
        }
    }
    let (flat, last) = (closes(&vec![0.1; 40]), |v: Value| v.as_array().unwrap()[39].as_f64().unwrap());
    assert_eq!([("cci", "value"), ("willr", "value"), ("stoch", "k"), ("adx", "adx"), ("atr", "value")].map(|(k, l)| last(ask(&flat, k, json!(kinds.iter().find(|x| x.0 == k).unwrap().1))[l].clone())), [0.0, -50.0, 50.0, 0.0, 0.0]);
    let quiet: Value = (0..40).map(|i| json!({"t": i, "h": 3.0, "l": 1.0, "c": 2.0 + (i % 2) as f64 * 0.5, "v": 0})).collect();      // a stretch without a single trade
    assert_eq!((last(ask(&quiet, "obv", json!({}))["value"].clone()), last(ask(&quiet, "vwap", json!({"period": 14}))["value"].clone())), (0.0, 6.5 / 3.0));
}

#[test]
fn thirty_thousand_bars_in_time() {
    let candles: Value = (0..30_000).map(|i| { let c = 50_000.0 + 900.0 * (i as f64 / 90.0).sin() + (i * 7919 % 101) as f64; json!({"t": i * 7200, "h": c + 40.0, "l": c - 35.0, "c": c, "v": 1 + i % 9}) }).collect();
    let all: Vec<Value> = asked_by_the_screen().into_iter().enumerate().map(|(i, (k, mut p))| {
        for (_, v) in p.iter_mut().filter(|p| ["period", "k", "slow"].contains(&p.0.as_str())) { *v = json!(200) }
        json!({"id": i, "type": k, "params": p})
    }).collect();
    let at = std::time::Instant::now();
    let r = compute(&json!({"candles": candles, "indicators": all}));
    let s = at.elapsed().as_secs_f64();
    println!("30,000 bars × {} kinds {s:.2} s", all.len());
    assert!(r["results"].as_object().unwrap().values().all(|x| x["series"].is_object()) && s < 20.0, "{s} s");      // for a debug build. A calculation that grows with the square of the bar count goes over it
}

#[test]
fn period_one_is_the_bar_itself() {
    let b = bars(&[[5.0, 1.0, 3.0, 1.0], [9.0, 2.0, 4.0, 1.0], [4.0, 3.0, 3.5, 1.0]]);
    let s = ask(&b, "dc", json!({"period": 1}));
    assert_eq!((&s["upper"], &s["lower"]), (&json!([5.0, 9.0, 4.0]), &json!([1.0, 2.0, 3.0])));
}
