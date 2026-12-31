//! The calculations of the board panels and the magnifier — the right answers are hand counts and closed formulas (not compared with the old Python).
use at_web::calc::{board::*, magnify::magnify};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const DAY: i64 = 86_400_000;
/// Bars from 0 on, `step` apart.
fn bars(c: impl IntoIterator<Item = f64>, step: i64) -> Vec<(i64, f64)> { c.into_iter().zip(0..).map(|(c, i)| (i * step, c)).collect() }
/// Log returns → bars (first value 100).
fn walk(r: impl IntoIterator<Item = f64>, step: i64) -> Vec<(i64, f64)> {
    let mut s = 0.0;
    bars([100.0].into_iter().chain(r.into_iter().map(|x| { s += x; 100.0 * f64::exp(s) })).collect::<Vec<_>>(), step)
}

#[test]
fn correlation_table_by_hand() {
    let (x, y) = (|i: i32| if i % 2 == 0 { 0.01 } else { -0.01 }, |i: i32| if i % 4 < 2 { 0.01 } else { -0.01 });      // correlation 0 between them
    let a = walk((0..24).map(x), DAY);
    let (opp, sum, flat) = (walk((0..24).map(|i| -3.0 * x(i)), DAY), walk((0..24).map(|i| x(i) + y(i)), DAY), walk((0..24).map(|_| 0.0), DAY));
    let r = corr(&[("A", &a), ("B", &opp), ("C", &sum), ("D", &flat)]).unwrap();
    assert_eq!(r, json!({"coins": ["A", "B", "C", "D"], "days": 24, "m": [[1.0, -1.0, 0.71, 0.0], [-1.0, 1.0, -0.71, 0.0], [0.71, -0.71, 1.0, 0.0], [0.0, 0.0, 0.0, 0.0]]}));
    let mut hole = opp.clone();
    hole.remove(7);
    let r = corr(&[("A", &a), ("B", &hole)]).unwrap();
    assert_eq!((&r["days"], &r["m"][0][1]), (&json!(23), &json!(-1.0)));      // days one symbol lacks are skipped by both
    assert!(corr(&[("A", &a), ("B", &opp[..19])]).unwrap_err().contains("only 19") && corr(&[("A", &a), ("B", &opp[..20])]).is_ok() && corr(&[]).is_err());
    let mut zero = a.clone();
    zero[5].1 = 0.0;
    assert!(corr(&[("A", &a), ("B", &zero)]).is_err());
}

#[test]
fn leader_is_found_at_its_lag() {
    let r = |i: i64| ((i * i * 41 % 101) as f64 - 50.0) / 1e4;      // remainders of squares = a series unlike itself when shifted
    let (btc, eth) = (walk((0..300).map(r), 60_000), walk((0..300).map(|i| r(i - 2)), 60_000));      // Ether takes the same path 2 minutes later
    let l = leadlag(&btc, &eth);
    assert_eq!((&l["n"], &l["need"], &l["lags"][7]), (&json!(300), &Value::Null, &json!([2, 1.0])));
    assert!(l["lags"].as_array().unwrap().iter().filter(|x| x[0] != 2).all(|x| x[1].as_f64().unwrap() < 0.5), "{l}");
    let few = leadlag(&btc[..60], &eth[..60]);
    assert_eq!((&few["n"], &few["need"], &few["lags"][5]), (&json!(59), &json!(60), &json!([0, null])));
    let mut gap = btc.clone();
    gap.drain(100..110);
    assert_eq!(leadlag(&gap, &eth)["n"], json!(289));      // the 10 missing bars, and the one bar that jumps over the gap
}

#[test]
fn hours_are_korean_hours() {
    let r = |k: i64| 0.001 * ((k + 9) % 24 + 1) as f64 * if k % 2 == 0 { 1.0 } else { -1.0 };      // 1970-01-01 00:00 (UTC) = 09:00 (KST)
    let h = hours(&walk((1..=72).map(r), 3_600_000)).unwrap();
    assert_eq!((&h["n"], &h["hours"]), (&json!(72), &json!((1..=24).map(|x| (x as f64) / 10.0).collect::<Vec<_>>())));
    assert!(hours(&walk((1..=47).map(r), 3_600_000)).is_err() && hours(&walk((1..=48).map(r), 3_600_000)).is_ok());
}

#[test]
fn regime_needs_direction_not_just_movement() {
    let states = |c: Vec<f64>| { let r = regime(&bars(c, DAY)).unwrap(); r["days"].as_array().unwrap().iter().map(|d| (d[2].as_f64().unwrap(), d[3].as_i64().unwrap())).collect::<Vec<_>>() };
    assert_eq!(states((0..30).map(|i| 100.0 + i as f64).collect()), vec![(1.0, 1); 10]);      // nothing is said of days without 20 days before them
    assert_eq!(states((0..30).map(|i| 100.0 - i as f64).collect()), vec![(1.0, -1); 10]);
    let steps = |first: f64| { let mut c = 1000.0; std::iter::once(c).chain((0..20).map(|i| { c += if i == 0 { first } else if i % 2 == 0 { 59.0 } else { -41.0 }; c })).collect::<Vec<_>>() };
    assert_eq!((states(steps(59.0)), states(steps(60.0))), (vec![(0.18, 0)], vec![(0.18, 1)]));      // 180/1000 = sideways up to the threshold, up from 181/1001
    let r = regime(&bars((0..111).map(|i| 100.0 + i as f64), DAY)).unwrap();
    assert_eq!((r["days"].as_array().unwrap().len(), &r["days"][0], &r["threshold"]), (90, &json!([21 * DAY, 121.0, 1.0, 1]), &json!(0.18)));
    assert!(regime(&bars(vec![1.0; 20], DAY)).is_err() && regime(&bars(vec![1.0; 21], DAY)).unwrap()["days"][0] == json!([20 * DAY, 1.0, 0.0, 0]));
}

#[test]
fn next_day_odds_by_hand() {
    let after = |tail: &[f64]| upprob(&bars([100.0; 19].into_iter().chain(tail.iter().copied()).collect::<Vec<_>>(), DAY)).unwrap();
    let one = after(&[101.0]);      // only one of 20 differs, so z = √19
    assert_eq!((&one["z"], &one["bin"], &one["up"], &one["days"], &one["bins"][9]), (&json!(4.36), &json!(9), &Value::Null, &json!(1), &json!({"lo": 2.0, "hi": null, "n": 0, "up": null})));
    let two = after(&[101.0, 102.0]);      // the day after √19 it rose, and now it is 1.85/√0.2275 = 3.88
    assert_eq!((&two["z"], &two["days"], &two["up"]), (&json!(3.88), &json!(2), &json!(100.0)));
    let three = after(&[101.0, 102.0, 101.0]);      // the day after 3.88 it fell, and now it is 0.8/√0.26 = 1.57 — that bin has no past day
    assert_eq!((&three["bins"][9], &three["z"], &three["bin"], &three["up"]), (&json!({"lo": 2.0, "hi": null, "n": 2, "up": 50.0}), &json!(1.57), &json!(8), &Value::Null));
    assert_eq!(after(&[99.0, 99.0])["bins"][0], json!({"lo": null, "hi": -2.0, "n": 1, "up": 0.0}));      // a day that did not move is not a day that rose
    let half = upprob(&bars([100.0; 10].into_iter().chain([102.0; 10]).collect::<Vec<_>>(), DAY)).unwrap();      // half and half gives z = exactly 1 → [1, 1.5)
    assert_eq!((&half["z"], &half["bin"], &half["bins"][7]["lo"]), (&json!(1.0), &json!(7), &json!(1.0)));
    let flat = upprob(&bars(vec![0.1; 25], DAY)).unwrap();
    assert_eq!((&flat["z"], &flat["bin"], &flat["bins"][5]["n"]), (&json!(0.0), &json!(5), &json!(5)));
    assert!(upprob(&bars(vec![1.0; 19], DAY)).is_err());
}

#[test]
fn profit_drawdown_and_pairs() {
    let t: Vec<(String, f64)> = [10.004, -4.0, -8.0, 3.0].iter().zip(1..).map(|(v, i)| (format!("2026-12-0{i}T00:00:00"), *v)).collect();
    let item = |kind: &str, at: &str, p: Value, r: Value| json!({"kind": kind, "symbol": "BTC", "paper": {"closed_at": at, "pnl_usd": p, "size_usd": 100}, "replay": {"pnl_usd": r, "size_usd": 200}});
    let par = json!({"a": {"items": [item("match", "2026-12-03", json!(1.5), json!(6.0)), item("extra", "2026-12-01", json!(1), json!(1)), item("match", "2026-12-01", json!(null), json!(1))]}, "b": {"items": [item("match", "2026-12-02", json!(-1), json!(-4))]}, "c": {"error": "x"}});
    let r = pnl(&t, &par);
    assert_eq!((&r["total"], &r["max_dd"], &r["trades"][0], &r["since"]), (&json!(1.0), &json!(-12.0), &json!(["2026-12-01T00:00:00Z", 10.0]), &json!("2026-11-21T00:00:00Z")));
    assert_eq!(r["pairs"], json!([{"engine": "b", "symbol": "BTC", "at": "2026-12-02", "paper": -1.0, "replay": -2.0}, {"engine": "a", "symbol": "BTC", "at": "2026-12-03", "paper": 1.5, "replay": 3.0}]));
    assert_eq!(pnl(&[("x".into(), -5.0)], &Value::Null)["max_dd"], json!(-5.0));      // losing from the start is measured from 0
}

#[test]
fn monte_carlo_matches_the_binomial() {
    let coin: Vec<f64> = (0..20).map(|i| if i % 2 == 0 { 1.0 } else { -1.0 }).collect();      // 20 coin flips: chance of a loss = P(heads < 10) = 41.19 %, the 5 % and 95 % points = ∓8
    let r = simulate(&coin, 100_000, 7);
    assert_eq!((&r["lo"][20], &r["mid"][20], &r["hi"][20], &r["lo"][0]), (&json!(-8.0), &json!(0.0), &json!(8.0), &json!(0.0)));
    assert!((r["loss_pct"].as_f64().unwrap() - 41.19).abs() < 0.7, "{}", r["loss_pct"]);
    let p = &r["some"];
    assert!(p.as_array().unwrap().len() == 40 && p[0].as_array().unwrap().windows(2).all(|w| (w[1].as_f64().unwrap() - w[0].as_f64().unwrap()).abs() == 1.0) && p[0] != p[1]);
    let skew: Vec<f64> = (0..20).map(|i| if i == 0 { 1.0 } else { 0.0 }).collect();      // chance of never being drawn (19/20)^20 = 35.8 % → the median is 1
    let r = simulate(&skew, 100_000, 7);
    assert!(r["mid"][20] == json!(1.0) && r["loss_pct"] == json!(0.0) && r["hi"][20] == json!(3.0));      // P(≤2) = 92.5% < 95% < P(≤3) = 98.4%
    let m = montecarlo(&coin);
    assert_eq!((&m["n"], &m["paths"], m["mid"].as_array().unwrap().len(), &m), (&json!(20), &json!(1000), 21, &montecarlo(&coin)));      // the same picture after a refresh
    assert_eq!(montecarlo(&coin[..19]), json!({"n": 19, "need": 20}));
}

#[test]
fn quote_and_reasons() {
    assert_eq!(quote(&bars([90.0, 80.0], DAY), 82.0).unwrap(), json!({"px": 82.0, "chg": 2.5, "line": [90.0, 80.0, 82.0]}));
    assert!(quote(&[], 1.0).is_err() && quote(&bars([0.0], DAY), 1.0).is_err());
    let c = |who: &str, side: i32| json!({"who": who, "what": "w", "v": 1, "line": 2, "side": side, "extra": 9});
    let (n, rows) = why(&json!([c("A", 0), c("B", 1), c("A", 1), c("B", -1), c("D", 1), c("C", 1), c("C", 2), c("E", 0)]));
    assert_eq!((n, rows.iter().map(|r| (r["who"].as_str().unwrap(), r["met"].as_i64().unwrap(), r["n"].as_i64().unwrap())).collect::<Vec<_>>()), (5, vec![("C", 2, 2), ("D", 1, 1), ("A", 1, 2), ("B", 1, 2)]));      // with equal shares the one that met more comes first. With one rising and one falling, one condition is met
    assert_eq!(rows[1]["conds"], json!([{"what": "w", "v": 1, "line": 2, "side": 1}]));
    assert_eq!(why(&Value::Null), (0, vec![]));
}

#[test]
fn holdings_average_price_and_shares() {
    let t = |tk: &str, px: f64, d: f64| json!({"ticker": tk, "price": px, "delta_usd": d});
    let st = json!({"initial_capital": 5000, "equity_curve": [["2026-12-01", 5000], ["2026-12-02", 2000.0]], "shares": {"XLE": 20.0, "TLT": 4, "OLD": 0},
        "trades": [t("XLE", 100.0, 1000.0), t("XLE", 200.0, 2000.0), t("XLE", 300.0, -0.0), t("TLT", 10.0, 1000.0), t("TLT", 20.0, -1990.0), t("TLT", 50.0, 200.0), t("XLE", 0.0, 9.0)]});
    let px = BTreeMap::from([("XLE".to_string(), Ok(165.0)), ("TLT".to_string(), Ok(45.0))]);
    let w = |state| [Wallet { label: "ETF", state }];
    let r = positions(16_000.0, vec![json!({"symbol": "BTC", "engine": "e", "usd": 900.0})], &w(Ok(st.clone())), &px, vec![]);
    assert_eq!(r["equity"], json!([{"symbol": "TLT", "engine": "ETF", "side": "long", "usd": 180.0, "pnl": -20.0},       // the 50 bought again after 99.5 % was sold
        {"symbol": "XLE", "engine": "ETF", "side": "long", "usd": 3300.0, "pnl": 300.0}]));       // 10 shares at 100 · 10 shares at 200 → 150
    assert_eq!((&r["share"], &r["unread"], &r["noted"]), (&json!({"equity": 19.3, "coin": 5.0, "cash": 75.7}), &json!([]), &json!([])));      // 3480 · 900 · 13620 ÷ 18000
    let odd = positions(0.0, vec![], &w(Ok(json!({"initial_capital": 100, "shares": {"NEW": 1}, "trades": []}))), &BTreeMap::from([("NEW".to_string(), Ok(5.0))]), vec![]);      // a holding without a trade row
    assert_eq!((&odd["equity"][0]["usd"], &odd["share"]["cash"], &odd["unread"]), (&Value::Null, &Value::Null, &json!(["ETF — no record of buying NEW"])));
    let half = json!({"initial_capital": 100, "shares": {"A": 5}, "trades": [t("A", 10.0, 100.0), t("A", 20.0, -100.0)]});      // selling half leaves the average price as it was
    assert_eq!(positions(0.0, vec![], &w(Ok(half)), &BTreeMap::from([("A".to_string(), Ok(12.0))]), vec![])["equity"][0], json!({"symbol": "A", "engine": "ETF", "side": "long", "usd": 60.0, "pnl": 10.0}));
    let stop = positions(0.0, vec![], &w(Ok(json!({"initial_capital": 100, "shares": {"A": 5, "B": 1}, "trades": [t("A", 10.0, 50.0), t("B", 10.0, 10.0)]}))), &BTreeMap::from([("A".to_string(), Err("the close stopped at 2026-12-01".to_string()))]), vec![]);
    assert_eq!((&stop["equity"][0]["pnl"], &stop["noted"]), (&Value::Null, &json!(["ETF — B no close (written at the price paid)", "ETF — A the close stopped at 2026-12-01 (written at the price paid)"])));
    let bad = positions(1000.0, vec![], &w(Err("broken".into())), &px, vec![]);
    assert_eq!((&bad["unread"], &bad["share"]), (&json!(["ETF — broken"]), &json!({"equity": null, "coin": null, "cash": null})));      // an unreadable wallet is not counted as 0
    assert_eq!(positions(1000.0, vec![], &w(Ok(Value::Null)), &px, vec!["list".into()])["share"]["cash"], Value::Null);
    assert_eq!(positions(1000.0, vec![], &w(Ok(Value::Null)), &px, vec![])["share"], json!({"equity": 0.0, "coin": 0.0, "cash": 100.0}));      // a wallet that has not started yet
}

#[test]
fn magnifier_says_which_path_is_real() {
    let up = magnify((1_798_243_200, 10.0, 15.0, 8.0, 12.0), 7200, ("", &[]));      // 2026-12-26 00:00
    assert_eq!(up, json!({"kind": "line", "n_subbars": 0, "fill_resolution": "synthetic_intrabar", "source": "synthetic_ohlc",
        "path": [{"t": "2026-12-26T00:00:00", "value": 10.0}, {"t": "2026-12-26T00:40:00", "value": 8.0}, {"t": "2026-12-26T01:20:00", "value": 15.0}, {"t": "2026-12-26T02:00:00", "value": 12.0}]}));
    let down = magnify((0, 12.0, 15.0, 8.0, 10.0), 300, ("5s", &[(-5, 1.0, 1.0, 1.0, 1.0), (300, 1.0, 1.0, 1.0, 1.0)]));      // with only those of the bars around it, it is the same as none
    assert_eq!((&down["kind"], down["path"].as_array().unwrap().iter().map(|p| p["value"].as_f64().unwrap()).collect::<Vec<_>>()), (&json!("line"), vec![12.0, 15.0, 8.0, 10.0]));
    let real = magnify((0, 12.0, 15.0, 8.0, 10.0), 300, ("5s", &[(-5, 1.0, 1.0, 1.0, 1.0), (0, 12.0, 13.0, 11.0, 12.5), (295, 12.5, 15.0, 8.0, 10.0), (300, 1.0, 1.0, 1.0, 1.0)]));
    assert_eq!((&real["kind"], &real["n_subbars"], &real["fill_resolution"], &real["source"], &real["path"][1]), (&json!("candles"), &json!(2), &json!("real_subbar"), &json!("real_subbar:5s"), &json!({"t": "1970-01-01T00:04:55", "o": 12.5, "h": 15.0, "l": 8.0, "c": 10.0})));
}
