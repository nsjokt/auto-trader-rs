//! Addresses and the shape of the answers — fixes the fields the readers really use: for the bot (at-runtime/src/quotes.rs) by calling its own code.
mod common;
use at_data::{collect::Cfg, door::Raw, httpd, http};
use common::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

const BTC: &str = "BINANCE:BTCUSDT.PERP";
fn market(u: &str) -> Raw {
    let raw = |s: &str| ok(serde_json::from_str(s).unwrap());
    let has = |x: &str| u.contains(x);
    if has("fapi/v1/ticker/price?") { return raw(r#"{"symbol":"SOLUSDT","price":"61.5","time":9}"#) }
    if has("fapi/v1/ticker/price") { return raw(r#"[{"symbol":"BTCUSDT","price":"48000.5","time":7},{"symbol":"SOLUSDT","price":"60.1","time":8}]"#) }
    if has("api/v3/ticker/price") { return raw(r#"[{"symbol":"XRPUSDT","price":"1.95"},{"symbol":"BTCUSDT","price":"48010"}]"#) }
    if has("tickers") { return raw(r#"{"code":"0","data":[{"instId":"ETH-USDT-SWAP","last":"1567.7","ts":"5"}]}"#) }
    if has("ticker/all") { return raw(r#"[{"market":"KRW-XRP","trade_price":2860.0,"trade_timestamp":4}]"#) }
    if has("upbit.com/v1/ticker?markets=KRW-XRP") { return raw(r#"[{"market":"KRW-XRP","trade_price":2859.0,"prev_closing_price":2900.0}]"#) }
    if has("orderbook?markets=KRW-XRP") { return raw(r#"[{"market":"KRW-XRP","orderbook_units":[{"ask_price":2861,"bid_price":2859,"ask_size":10,"bid_size":20}]}]"#) }
    if has("instruments") { return raw(r#"{"code":"0","data":[{"instId":"ETH-USDT-SWAP","state":"live","ctVal":"0.1"}]}"#) }
    if has("market/books") { return raw(r#"{"code":"0","data":[{"bids":[["1567","10"],["1566","1"]],"asks":[["1568","20"]]}]}"#) }
    if has("market/trades") { return raw(r#"{"code":"0","data":[{"side":"sell","sz":"30","px":"1567","ts":"12"},{"side":"buy","sz":"10","px":"1568","ts":"11"}]}"#) }
    if has("fundingRate") { return raw(r#"[{"symbol":"SOLUSDT","fundingTime":1798128000000,"fundingRate":"0.0001"},{"symbol":"SOLUSDT","fundingTime":1798156800001,"fundingRate":"0.00003413"}]"#) }
    if has("FX_USDKRW") { return raw(r#"{"exchangeInfo":{"reutersCode":"FX_USDKRW","closePrice":"1,467.20"}}"#) }
    if has("ticker/24hr") { return raw(r#"{"lastPrice":"1.95","priceChangePercent":"-1.25"}"#) }
    good(u)
}
fn serve(w: &World) -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let s = w.s.clone();
    std::thread::spawn(move || httpd::serve(l, Default::default(), |_, _| http::BODY_CAP, move |r| http::handle(&s, &r)));
    base
}
fn call(w: &World, method: &str, target: &str) -> (u16, Value) {
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    let query = q.split('&').filter(|x| !x.is_empty()).map(|x| { let (a, b) = x.split_once('=').unwrap(); (a.to_string(), b.to_string()) }).collect();
    let r = http::handle(&w.s, &httpd::Req { method: method.into(), path: path.into(), query, headers: vec![], body: vec![], peer: "127.0.0.1".parse().unwrap() });
    let httpd::Body::Bytes(b) = r.body else { panic!() };
    (r.status, serde_json::from_slice(&b).unwrap())
}
fn get(w: &World, t: &str) -> (u16, Value) { call(w, "GET", t) }
fn has(v: &Value, keys: &[&str]) { for k in keys { assert!(v.get(k).is_some(), "no {k}: {v}") } }

#[test]
fn the_bot_reads_every_price_it_asks_for() {
    let w = world("bot", &[(BTC, "1h")], Some(T0), same, market);
    w.s.poll_prices();
    let q = at_runtime::quotes::Quotes::new(&serve(&w));
    assert_eq!([BTC, "BINANCE:XRPUSDT.SPOT", "OKX:ETHUSDT.PERP"].map(|i| q.price(i).unwrap()), [48000.5, 1.95, 1567.7]);
    assert_eq!(q.price("UPBIT:KRW-XRP.SPOT"), Ok(2859.0));           // the first time only this one is asked, after that they come together
    w.s.poll_prices();
    assert_eq!(q.price("UPBIT:KRW-XRP.SPOT"), Ok(2860.0));
    let (b, a) = q.book("OKX:ETHUSDT.PERP").unwrap();
    assert_eq!((b[0].price, b[0].size, b.len(), a[0].size), (1567.0, 1.0, 2, 2.0));      // contracts → coins
    assert_eq!(q.book("UPBIT:KRW-XRP.SPOT").unwrap().0[0].size, 20.0);
    assert_eq!((q.fx(), q.funding("BINANCE:SOLUSDT.PERP", 1798128000000, 1798156800001).unwrap()), (Ok(1467.2), vec![(1798128000000, 0.0001), (1798156800001, 0.00003413)]));
    assert!(q.price("BINANCE:NOPEUSDT.PERP").unwrap_err().contains(": 404 "));      // an unknown symbol is a 404 — the bot does not ask the exchange itself
}
fn same<T>(x: T) -> T { x }

#[test]
fn a_price_older_than_ten_seconds_is_never_given() {
    static DOWN: AtomicBool = AtomicBool::new(false);
    let w = world("old", &[(BTC, "1h")], Some(T0), same, |u| if DOWN.load(Relaxed) && !u.contains('?') { Raw { status: 503, ..Default::default() } } else { market(u) });
    let sol = "/price?inst_id=BINANCE:SOLUSDT.PERP";
    at(T0);
    w.s.poll_prices();
    DOWN.store(true, Relaxed);
    at(T0 + 10_000);
    w.s.poll_prices();
    assert_eq!(get(&w, sol), (200, json!({"px": 60.1, "source": "all"})));
    at(T0 + 10_001);
    assert_eq!(get(&w, sol), (200, json!({"px": 61.5, "source": "rest"})));      // when it is stale only that symbol is asked again
    let p = get(&w, "/prices").1;
    assert_eq!((p["prices"][BTC]["recv"].as_i64(), p["watch"]["binance_perp"]["errors"].as_u64()), (Some(T0), Some(1)));
}

#[test]
fn python_readers_find_their_columns() {
    let w = world("cols", &[(BTC, "1h"), ("OKX:ETHUSDT.PERP", "2h")], Some(T0), same, market);
    at(T0 + 61_000);
    for _ in 0..3 { w.step(); }
    assert_eq!(get(&w, "/health"), (200, json!({"ok": true, "series": 2})));
    let rows = get(&w, "/status").1;
    for r in rows.as_array().unwrap() { has(r, &["inst_id", "tf", "last_closed", "stale", "errors_run", "conflicts", "rejected", "auto", "lag_s", "venue", "last_error"]) }      // client.summarize · board._venue
    let v = get(&w, "/venues").1;
    for k in ["binance_perp", "okx"] { has(&v[k], &["drift_ms", "paused", "requests", "weight_1m", "resting", "until"]); has(&v[k]["requests"], &["max_min_1h", "last_min", "hour"]) }
    let b = get(&w, &format!("/bars?inst_id={BTC}&tf=1h&n=3")).1;
    has(&b, &["bars", "columns", "gaps", "last_closed", "lag_s", "flags", "gate_version", "adjust"]);
    assert_eq!((b["columns"].clone(), b["bars"].as_array().unwrap().len(), b["last_closed"].as_i64()), (json!(["open_time", "open", "high", "low", "close", "base_vol", "flag"]), 3, Some(T0 - H)));
    assert_eq!(get(&w, "/trades?inst_id=OKX:ETHUSDT.PERP&n=100").1, json!({"trades": [[11, 1568.0, 1.0, "buy"], [12, 1567.0, 3.0, "sell"]]}));
    assert_eq!(get(&w, "/book?inst_id=OKX:ETHUSDT.PERP&depth=1").1, json!({"bids": [[1567.0, 1.0]], "asks": [[1568.0, 2.0]]}));
}

#[test]
fn a_series_being_filled_says_so_and_a_missing_bar_is_a_gap() {
    let w = world("fill", &[("OKX:ETHUSDT.PERP", "2h")], None, same, market);
    assert_eq!(get(&w, "/bars?inst_id=OKX:ETHUSDT.PERP&tf=2h").1["gaps"], json!([[null, null, "BACKFILLING"]]));
    let d = dir("gap");
    fill(&d.join("market"), &[(BTC, "1h")], T0 - 3 * H, 5);
    fill(&d.join("market"), &[(BTC, "1h")], T0, 2);
    let w = open(d.clone(), registry(&d, &[(BTC, "1h")]), same, market);
    let b = get(&w, &format!("/bars?inst_id={BTC}&tf=1h&start={}&end={}", T0 - 5 * H, T0)).1;
    assert_eq!((b["gaps"].clone(), b["bars"].as_array().unwrap().len()), (json!([[T0 - 3 * H, T0 - 3 * H, "MISSING"]]), 4));
}

/// Answers the moment the awaited bar is stored.
#[test]
fn waiting_for_a_bar_ends_when_it_is_stored() {
    let w = world("wait", &[(BTC, "1h")], Some(T0), same, market);
    w.step();
    at(T0 + H + 8_000);
    let t = Instant::now();
    std::thread::scope(|x| {
        let h = x.spawn(|| get(&w, &format!("/bars?inst_id={BTC}&tf=1h&n=1&wait_for={T0}&wait_s=5")).1["bars"][0][0].as_i64());
        std::thread::sleep(Duration::from_millis(300));
        w.step();
        assert_eq!(h.join().unwrap(), Some(T0));
    });
    assert!((250..3_000).contains(&t.elapsed().as_millis()), "{:?}", t.elapsed());
}

#[test]
fn a_passing_look_registers_nothing_and_is_remembered_ten_seconds() {
    static N: AtomicUsize = AtomicUsize::new(0);
    let w = world("pass", &[(BTC, "1h")], Some(T0), same, |u| {
        if !u.contains("limit=") && !u.contains("count=") { return market(u) }
        N.fetch_add(1, Relaxed);
        at(now() + 500);
        if let Some(n) = int(u, "count") { let end = 1000 - 200 * (N.load(Relaxed) as i64 - 1); return ok((0..n).map(|i| json!({"candle_date_time_utc": format!("{}T00:00:00", at_data::calendar::iso(end - i)), "opening_price": 1, "high_price": 2, "low_price": 1, "trade_price": end - i, "candle_acc_trade_volume": 3})).collect()) }
        ok(json!([[T0, "1", "2", "1", "2", "3", T0 + H, "1", 1, "1", "1", "0"]]))
    });
    let t0 = now();
    let u = "/pass?venue=upbit&kind=klines&symbol=XRP&tf=1d&limit=500";
    let (c, v) = get(&w, u);
    let t: Vec<i64> = v["candles"].as_array().unwrap().iter().map(|x| x[4].as_i64().unwrap_or(x[4].as_f64().unwrap() as i64)).collect();
    assert_eq!((c, t.len(), t[0], t[499], N.load(Relaxed)), (200, 500, 501, 1000, 3));      // three times 200, by time, no overlap
    assert!(t.windows(2).all(|x| x[1] == x[0] + 1));
    let sent = w.sent.lock().unwrap()[1].1.clone();
    assert!(sent.contains("&to=1972-03-12T00%3A00%3A00Z") && sent.contains("count=200"), "{sent}");      // the second page is before the first bar received (day 801)
    at(t0 + 9_999);
    get(&w, u);
    assert_eq!(N.load(Relaxed), 3);
    at(t0 + 10_001);
    get(&w, u);
    assert_eq!(N.load(Relaxed), 6);
    assert_eq!(get(&w, "/pass?venue=binance_perp&kind=klines&symbol=SOL&tf=2h&limit=1").1["candles"], json!([[T0, 1.0, 2.0, 1.0, 2.0, 3.0]]));      // gives the running bar too
    assert_eq!(get(&w, "/pass?venue=binance&kind=ticker24&symbol=XRP"), (200, json!({"price": 1.95, "chg_pct": -1.25})));
    assert_eq!(w.s.count(), 1);
    for bad in ["venue=bybit&kind=klines&symbol=XRP&tf=1d", "venue=binance&kind=klines&symbol=XRP%26limit&tf=1d", "venue=binance&kind=klines&symbol=xrp&tf=1d", "venue=binance&kind=klines&symbol=&tf=1d", "venue=binance&kind=klines&symbol=AAAAAAAAAAAAAAAAAAAAA&tf=1d",
        "venue=binance&kind=klines&symbol=XRP&tf=7h", "venue=upbit&kind=klines&symbol=XRP&tf=2h", "venue=binance&kind=klines&symbol=XRP&tf=1d&limit=1001", "venue=binance&kind=klines&symbol=XRP&tf=1d&before_ms=x", "venue=binance&kind=book&symbol=XRP", "kind=klines&symbol=XRP&tf=1d"] { assert_eq!(get(&w, &format!("/pass?{bad}")).0, 422, "{bad}") }
}

#[test]
fn bad_requests_get_an_answer_and_an_unknown_address_is_404() {
    let w = world("bad", &[(BTC, "1h")], Some(T0), same, market);
    for (m, t, code) in [
        ("GET", "/stream", 404), ("GET", "/", 404), ("POST", "/bars?inst_id=x&tf=1h", 405), ("GET", "/approve", 405), ("GET", "/bars", 422), ("GET", "/bars?inst_id=BINANCE:BTCUSDT.PERP&tf=1h&n=0", 422),
        ("GET", "/bars?inst_id=BINANCE:BTCUSDT.PERP&tf=1h&n=20001", 422), ("GET", "/bars?inst_id=BINANCE:BTCUSDT.PERP&tf=1h&wait_s=6", 422), ("GET", "/bars?inst_id=BINANCE:BTCUSDT.PERP&tf=1h&wait_s=NaN", 422), ("GET", "/bars?inst_id=BINANCE:BTCUSDT.PERP&tf=1h&adjust=x", 422),
        ("GET", "/bars?inst_id=BINANCE:BTCUSDT.PERP&tf=1h&start=9999999999999999", 422), ("GET", "/bars?inst_id=nope&tf=1h", 404), ("GET", "/price?inst_id=US:XLE.EQ", 404), ("GET", "/book?inst_id=BINANCE:BTCUSDT.PERP&depth=101", 422),
        ("GET", "/funding?inst_id=BINANCE:BTCUSDT.SPOT&start=1&end=2", 400), ("GET", "/funding?inst_id=BINANCE:BTCUSDT.PERP&start=3&end=2", 400),
        ("POST", "/approve?inst_id=BINANCE:BTCUSDT.PERP&tf=1h&open_time=1&reason=abc", 400), ("POST", "/approve?inst_id=BINANCE:BTCUSDT.PERP&tf=1h&open_time=3600000&reason=ab", 422), ("POST", "/approve?inst_id=BINANCE:ETHUSDT.PERP&tf=1h&open_time=3600000&reason=abc", 404),
        ("POST", "/approve?inst_id=BINANCE:BTCUSDT.PERP&tf=1h&open_time=3600000&reason=abc", 200),
    ] { let (c, v) = call(&w, m, t); assert_eq!(c, code, "{m} {t} {v}"); assert!(code == 200 || v["error"].is_string()) }
    assert_eq!(get(&w, "/bars?inst_id=nope&tf=1h").1["error"], "REJECTED");
}

/// Exchange rate: when Naver is down the next source, when all are down the daily file, and without that the fixed value engines refuse. Told once.
#[test]
fn the_exchange_rate_falls_back_in_order() {
    let dead = |_: &str| Raw { status: 500, ..Default::default() };
    let w = world("fx1", &[(BTC, "1h")], Some(T0), same, |u| if u.contains("exchangerate-api") { ok(json!({"rates": {"KRW": 1470.5}})) } else { Raw { status: 500, ..Default::default() } });
    assert_eq!(get(&w, "/fx").1, json!({"rate": 1470.5, "source": "exchangerate-api"}));
    use arrow_array::{ArrayRef, Float64Array, RecordBatch, TimestampNanosecondArray};
    let file = dir("fxfile").join("KRW.parquet");
    let day = at_data::calendar::day(2026, 12, 24) * D * 1_000_000;
    let b = RecordBatch::try_from_iter([("timestamp", std::sync::Arc::new(TimestampNanosecondArray::from(vec![day, day + D * 1_000_000])) as ArrayRef), ("close", std::sync::Arc::new(Float64Array::from(vec![1465.0, f64::NAN])))]).unwrap();
    let mut f = parquet::arrow::ArrowWriter::try_new(std::fs::File::create(&file).unwrap(), b.schema(), None).unwrap();
    f.write(&b).unwrap();
    f.close().unwrap();
    let w = world("fx2", &[(BTC, "1h")], Some(T0), |c| Cfg { fx: Some(file), ..c }, dead);
    assert_eq!(get(&w, "/fx").1, json!({"rate": 1465.0, "source": "parquet"}));      // the empty value of a day not finished yet is skipped
    let w = world("fx3", &[(BTC, "1h")], Some(T0), |c| Cfg { state: Some(c.root.parent().unwrap().into()), ..c }, dead);
    for k in 0..3 { at(T0 + k * 301_000); assert_eq!(get(&w, "/fx").1, json!({"rate": 1400.0, "source": "constant"})); }
    assert_eq!(std::fs::read_dir(w.d.join("alert_outbox")).unwrap().count(), 1);
    let q = at_runtime::quotes::Quotes::new(&serve(&w));
    assert!(q.fx().unwrap_err().contains("source failed"));
}
