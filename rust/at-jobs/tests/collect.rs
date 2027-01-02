//! The four small collectors — they only append and never touch old rows.
use at_jobs::collect::{app_ranks, basis, bithumb, top_n};
use at_jobs::Res;
use serde_json::{json, Value};
use std::path::PathBuf;

const NOW: i64 = 1_798_243_200_000_000;      // 2026-12-26T00:00
const DAY: i64 = 86_400_000_000;
fn dir(n: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("at_collect_{n}_{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn ok(v: Value) -> Res<(u16, String)> { Ok((200, v.to_string())) }

#[test]
fn top_n_is_one_line_a_day() {
    let (d, p) = (dir("top"), "top_n_history.jsonl");
    let mut coins: Vec<Value> = (1..=60).map(|r| json!({"symbol": format!("c{r}"), "rank": r, "quotes": {"USD": {"market_cap": 1e9 / r as f64}}})).collect();
    (coins[0], coins[2]) = (json!({"symbol": "usdt", "rank": 1}), json!({"symbol": "DEAD", "rank": 0}));
    coins.reverse();
    let get = |_: &str| ok(json!(coins));
    std::fs::write(d.join(p), "{\"date\":\"2026-12-24\",\"rows\":[]}\n{\"date\":\"2026-12-25\",\"ro").unwrap();      // died yesterday in mid-write
    top_n(&d, NOW, &get).unwrap();
    let t = std::fs::read_to_string(d.join(p)).unwrap();
    let l: Vec<&str> = t.lines().collect();
    assert_eq!((l.len(), l[0], t.ends_with('\n')), (2, "{\"date\":\"2026-12-24\",\"rows\":[]}", true));
    let v: Value = serde_json::from_str(l[1]).unwrap();
    assert_eq!((v["date"].as_str(), v["rows"].as_array().unwrap().len(), &v["rows"][0], &v["rows"][1], v["rows"][49][0].as_str()), (Some("2026-12-26"), 50, &json!(["C2", 1, 5e8]), &json!(["C4", 2, 2.5e8]), Some("C52")));
    top_n(&d, NOW + 3600_000_000, &|_| panic!()).unwrap();                                                    // on the same day it does not even ask
    assert!(top_n(&d, NOW + DAY, &|_| ok(json!(coins[..20]))).is_err() && std::fs::read_to_string(d.join(p)).unwrap() == t);
    std::fs::write(d.join(p), "broken\n{\"date\":\"2026-12-24\"}\n").unwrap();
    assert!(top_n(&d, NOW, &get).is_err() && std::fs::read_to_string(d.join(p)).unwrap() == "broken\n{\"date\":\"2026-12-24\"}\n");
}

#[test]
fn bithumb_keeps_new_notices_and_changed_warnings() {
    let d = dir("bit");
    let n = |i: i32| json!({"title": format!("공지 {i}"), "categories": ["안내", "유의"], "pc_url": format!("u{i}"), "published_at": "2026-12-26 09:00:00"});
    let m = |a: &str, b: Value| json!([{"market": "KRW-A", "market_warning": a}, {"market": "KRW-B", "market_warning": b}]);
    let go = |notices: Value, market: Value| bithumb(&d, NOW, &|u| if u.contains("notices") { ok(notices.clone()) } else { ok(market.clone()) });
    let lines = |f: &str| std::fs::read_to_string(d.join(f)).unwrap_or_default().lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).collect::<Vec<_>>();
    go(json!([n(2), n(1), n(2)]), m("NONE", json!("NONE"))).unwrap();
    assert_eq!(lines("bithumb_notices.jsonl"), [json!({"title": "공지 2", "categories": ["안내", "유의"], "url": "u2", "published_at_kst": "2026-12-26 09:00:00", "fetched_at": "2026-12-26T00:00:00"}), json!({"title": "공지 1", "categories": ["안내", "유의"], "url": "u1", "published_at_kst": "2026-12-26 09:00:00", "fetched_at": "2026-12-26T00:00:00"})]);
    assert_eq!(lines("bithumb_warning_log.jsonl").len(), 2);                                                  // every symbol the first time
    go(json!([n(3), n(2)]), m("CAUTION", json!("NONE"))).unwrap();
    go(json!([n(3), n(2)]), m("NONE", json!("NONE"))).unwrap();                                               // a warning lifted is a change too
    assert_eq!(lines("bithumb_notices.jsonl").len(), 3);
    assert_eq!(lines("bithumb_warning_log.jsonl")[2..].iter().map(|r| format!("{} {}", r["market"], r["market_warning"])).collect::<Vec<_>>(), ["\"KRW-A\" \"CAUTION\"", "\"KRW-A\" \"NONE\""]);
    assert!(go(json!([]), m("CAUTION", json!("NONE"))).unwrap_err().contains("notices"));                        // if one fails the other is still written
    assert_eq!((lines("bithumb_notices.jsonl").len(), lines("bithumb_warning_log.jsonl").len()), (3, 5));
    assert!(go(json!([n(4)]), json!([])).is_err() && lines("bithumb_notices.jsonl").len() == 4);
    // An answer without the warning state is not written as 'lifted', nor a notice without a title as an empty text
    assert!(go(json!([n(4)]), m("NONE", Value::Null)).unwrap_err().contains("KRW-B") && lines("bithumb_warning_log.jsonl").len() == 5);
    assert!(go(json!([{"pc_url": "u9", "published_at": "2026-12-26 09:00:00"}]), m("CAUTION", json!("NONE"))).unwrap_err().contains("u9") && lines("bithumb_notices.jsonl").len() == 4);
}

#[test]
fn app_ranks_saves_what_it_got_and_says_what_it_did_not() {
    let d = dir("app");
    let feed = json!({"feed": {"entry": (1..=50).map(|i| json!({"id": {"attributes": {"im:id": i.to_string()}}, "im:name": {"label": format!("app{i}")}})).collect::<Vec<_>>()}});
    let mut short = feed.clone();
    short["feed"]["entry"].as_array_mut().unwrap().pop();
    assert!(app_ranks(&d, NOW, &|_| Ok((503, "".into()))).is_err() && std::fs::read_dir(&d).unwrap().count() == 0);
    let e = app_ranks(&d, NOW, &|u| if u.contains("/us/") && u.contains("genre=6015") { ok(short.clone()) } else { ok(feed.clone()) }).unwrap_err();
    assert!(e.contains("us_6015") && !e.contains("kr_"), "{e}");
    let o = std::process::Command::new("gzip").args(["-dc", d.join("20261226.json.gz").to_str().unwrap()]).output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v, json!({"collected_at_utc": "2026-12-26T00:00:00+00:00", "feeds": {"kr_6015": (1..=50).map(|i| json!({"rank": i, "id": i.to_string(), "name": format!("app{i}")})).collect::<Vec<_>>(), "kr_all": v["feeds"]["kr_6015"], "us_all": v["feeds"]["kr_6015"], "us_6015": null}}));
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
    app_ranks(&d, NOW, &|_| panic!()).unwrap();                                                               // that day's file is not overwritten
}

#[test]
fn basis_alerts_once_above_ten_percent() {
    let d = dir("basis");
    let (st, out) = (d.join("s/basis_state.json"), d.join("out"));
    std::fs::create_dir_all(d.join("s")).unwrap();
    // (name, days left, yearly) — spot 100
    let go = |rows: &[(&str, i64, f64)]| {
        let f: Vec<Value> = rows.iter().map(|r| json!({"instId": r.0, "expTime": ((NOW + r.1 * DAY) / 1000).to_string()})).collect();
        let t: Vec<Value> = rows.iter().map(|r| json!({"instId": r.0, "last": (100.0 * (1.0 + r.2 * r.1 as f64 / 365.0)).to_string()})).collect();
        basis(&st, &out, NOW, &|u| ok(json!({"code": "0", "data": if u.contains("instruments") { json!(f) } else if u.contains("instType=FUTURES") { json!(t) } else { json!([{"last": "100"}]) }})))
    };
    let told = || std::fs::read_dir(&out).map(|d| d.count()).unwrap_or(0);
    go(&[("BTC-USD-270326", 90, 0.099), ("ETH-USD-270102", 7, 0.5), ("ETH-USD-271225", 364, 0.5), ("BTC-USD_UM-270326", 90, 0.5), ("SOL-USD-270326", 90, 0.5)]).unwrap();
    assert_eq!(told(), 0);
    let said = go(&[("BTC-USD-270326", 73, 0.12)]).unwrap();
    assert!(said.contains("alerts 1") && told() == 1, "{said}");
    let l: Value = serde_json::from_slice(&std::fs::read(std::fs::read_dir(&out).unwrap().next().unwrap().unwrap().path()).unwrap()).unwrap();
    assert_eq!((l["text"].as_str().unwrap(), l["level"].as_str(), l["source"].as_str()), ("🚨 Quarterly basis reached the line for action: BTC-USD-270326 +12.0% a year (73d left, basis +2.40%) — see the cash-and-carry playbook (docs/quarterly_basis_playbook). Switching it on = the user decides.", Some("warning"), Some("basis_watch")));
    go(&[("BTC-USD-270326", 73, 0.12)]).unwrap();
    go(&[("BTC-USD-270326", 73, 0.08)]).unwrap();
    go(&[("BTC-USD-270326", 73, 0.12)]).unwrap();
    assert_eq!(told(), 1);                                                                                    // does not ring again before falling below 7.5 %
    go(&[("BTC-USD-270326", 73, 0.07)]).unwrap();
    go(&[("BTC-USD-270326", 73, 0.12)]).unwrap();
    assert_eq!(told(), 2);
    std::fs::write(&st, r#"{"ETH-USD-270326": {"armed": false, "last_level": "alert"}, "BTC-USD-260626": {"armed": true, "last_level": ""}}"#).unwrap();
    go(&[("ETH-USD-270326", 73, 0.12)]).unwrap();                                                            // a contract that only got the old 8 % alert
    let s: Value = serde_json::from_slice(&std::fs::read(&st).unwrap()).unwrap();
    assert!(told() == 3 && s["BTC-USD-260626"]["armed"] == true && s["ETH-USD-270326"]["last_level"] == "action");
    assert!(go(&[("ETH-USD-270102", 7, 0.5)]).is_err());
    assert!(go(&[("BTC-USD-270326", 73, 0.01), ("ETH-USD-270326", 73, f64::NAN)]).unwrap().contains("no price: ETH-USD-270326"));
    assert!(basis(&st, &out, NOW, &|_| ok(json!({"code": "50011", "data": [{}]}))).is_err() && basis(&st, &out, NOW, &|_| ok(json!({"code": "0", "data": []}))).is_err());
}

/// A contract without an expiry neither stops the others nor makes their alert go out at every run.
#[test]
fn a_contract_without_an_expiry_is_left_out() {
    let d = dir("basis_odd");
    let (st, out) = (d.join("s/basis_state.json"), d.join("out"));
    std::fs::create_dir_all(d.join("s")).unwrap();
    let f = json!([{"instId": "BTC-USD-270326", "expTime": ((NOW + 73 * DAY) / 1000).to_string()}, {"instId": "ETH-USD-270326"}]);
    let t = json!([{"instId": "BTC-USD-270326", "last": (100.0 * (1.0 + 0.12 * 73.0 / 365.0)).to_string()}]);
    let go = |now: i64| basis(&st, &out, now, &|u| ok(json!({"code": "0", "data": if u.contains("instruments") { f.clone() } else if u.contains("instType=FUTURES") { t.clone() } else { json!([{"last": "100"}]) }})));
    for k in 0..4 { assert!(go(NOW + k * 900_000_000).unwrap().contains("ETH-USD-270326 (no expiry)")); }
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);
}
