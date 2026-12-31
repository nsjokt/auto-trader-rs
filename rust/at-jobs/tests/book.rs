//! Record of order books: the summary values · one symbol's failure stays with it · a minute that could not be written goes with the next.
use at_jobs::book::{cols, key, snapshot, summarize, Book};
use at_jobs::daily::{read, Cell};
use serde_json::{json, Value};
use std::collections::HashMap;

const T: f64 = 1_798_279_200.0;      // 2026-12-26 10:00 UTC
fn book(ts: f64) -> Value { json!({"ts": ((ts * 1e3) as i64).to_string(), "bids": [["99.95", "10", "1"], ["99.6", "20", "1"], ["98", "5", "1"]], "asks": [["100.05", "4", "1"], ["100.4", "6", "1"]]}) }
fn at(r: &[Cell], name: &str) -> Cell { r[cols().iter().position(|c| c.0 == name).unwrap()].clone() }
fn near(r: &[Cell], name: &str, want: f64) { let Cell::F(x) = at(r, name) else { panic!("{name} blank") }; assert!((x - want).abs() < 1e-9, "{name} {x}") }

#[test]
fn one_book_becomes_one_row() {
    let r = summarize(&book(T), 0.1, "BTCUSDT").unwrap();
    assert_eq!((r.len(), cols().len()), (52, 52));
    assert_eq!((at(&r, "ts"), at(&r, "symbol")), (Cell::I(1_798_279_200_000), Cell::S("BTCUSDT".into())));
    for (k, v) in [("mid", 100.0), ("spread_bp", 10.0), ("bid_0.1", 99.95), ("ask_0.1", 40.02), ("bid_0.5", 99.95 + 199.2), ("bid_2.0", 99.95 + 199.2 + 49.0), ("b0p", 99.95), ("b0q", 1.0), ("a1p", 100.4), ("a1q", 0.6), ("b2q", 0.5)] { near(&r, k, v) }
    // When the book does not reach that range it is 'none', not 'the sum up to there'
    assert_eq!(["ask_0.5", "ask_1.0", "ask_2.0", "a2p", "a2q", "b3p", "b9q"].map(|k| at(&r, k)), [const { Cell::No }; 7]);
    let mut thin = book(T);
    thin["bids"].as_array_mut().unwrap().pop();
    assert_eq!(["bid_1.0", "bid_2.0"].map(|k| at(&summarize(&thin, 0.1, "X").unwrap(), k)), [const { Cell::No }; 2]);
    assert_eq!(cols()[10..16].iter().map(|c| &c.0[..]).collect::<Vec<_>>(), ["bid_2.0", "ask_2.0", "b0p", "b0q", "a0p", "a0q"]);
    assert!(summarize(&book(T), 0.0, "X").is_none() && summarize(&json!({"ts": "1", "bids": [], "asks": [["1", "1"]]}), 1.0, "X").is_none());
    for (side, row) in [("bids", json!(["100.05", "1"])), ("bids", json!(["0", "1"])), ("asks", json!(["100.05", "-1"]))] {      // crossed book · price 0 · negative quantity
        let mut b = book(T);
        b[side][0] = row;
        assert!(summarize(&b, 0.1, "X").is_none(), "{side}");
    }
}

fn answer(url: &str, ts: f64, bad: &str) -> (u16, String, Option<f64>) {
    let v = if url.contains("/instruments?") { json!(["BTC", "ETH", "SOL", "XRP", "DOGE", "BNB", "ADA", "LINK", "AVAX", "SUI"].map(|c| json!({"instId": format!("{c}-USDT-SWAP"), "ctVal": "0.1"}))) } else if !bad.is_empty() && url.contains(bad) { return (502, "bad".into(), None) } else { json!([book(ts)]) };
    (200, json!({"code": "0", "data": v}).to_string(), None)
}

#[test]
fn one_coin_failing_leaves_the_others() {
    let d = std::env::temp_dir().join(format!("at_book_{}", std::process::id())).join("orderbook");
    std::fs::remove_dir_all(d.parent().unwrap()).ok();
    std::fs::create_dir_all(&d).unwrap();
    let mut b = Book::default();
    let mut minute = |t: f64, bad: &str| b.minute(&d, t, &|u| u.iter().map(|u| answer(u, t, bad)).collect());
    assert_eq!(minute(T, "").unwrap(), 10);
    assert_eq!(minute(T + 60.0, "instId=SOL-").unwrap(), 9);
    let st = |d: &std::path::Path| serde_json::from_slice::<Value>(&std::fs::read(d.join("collector_status.json")).unwrap()).unwrap();
    assert_eq!((&st(&d)["rows"], &st(&d)["missed"]), (&json!(9), &json!(1)));
    // A minute the disk refused is held for the next one
    let p = d.join("ob_20261226.parquet");
    std::fs::rename(&d, d.with_extension("x")).unwrap();
    std::fs::write(&d, "").unwrap();
    assert!(minute(T + 120.0, "").is_err());
    std::fs::remove_file(&d).unwrap();
    std::fs::rename(d.with_extension("x"), &d).unwrap();
    minute(T + 180.0, "").unwrap();
    let r = read(&p, &cols()).unwrap();
    assert_eq!((r.len(), r.iter().map(key).collect::<std::collections::HashSet<_>>().len()), (39, 39));
    assert_eq!(minute(T + 180.0, "").unwrap(), 10);      // the same book received again is still one row
    assert_eq!(read(&p, &cols()).unwrap().len(), 39);
    let before = st(&d)["updated"].clone();
    assert!(minute(T + 240.0, "-SWAP&sz").unwrap_err().contains("not one book, all not received"));
    assert_eq!(st(&d)["updated"], before);      // so that the screen does not see it as 'alive'
    assert_eq!(std::fs::read_to_string(d.join("alive_20261226.txt")).unwrap(), "10:00\n10:01\n10:03\n");      // a minute with nothing received was not alive
    let (rows, bad) = snapshot(&HashMap::new(), &|u| u.iter().map(|u| answer(u, T, "")).collect());
    assert_eq!((rows.len(), bad.len()), (0, 10));
}
