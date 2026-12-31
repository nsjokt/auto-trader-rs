//! Checking results — failures, empty, short and odd answers go in: do they show as an error or alert instead of passing in silence?
mod common;
use at_data::{collect::Cfg, day::Days, door::Raw, equity::{self, Daily, Day}, httpd, price::No, snapshot, store::{Series, Store}, venue::{us as cal, Place}};
use common::*;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

const BTC: &str = "BINANCE:BTCUSDT.PERP";
const ETH: &str = "BINANCE:ETHUSDT.PERP";
fn told(c: Cfg) -> Cfg { Cfg { state: Some(c.root.parent().unwrap().into()), ..c } }
fn outbox(w: &World) -> String {
    let d = std::fs::read_dir(w.d.join("alert_outbox")).into_iter().flatten();
    d.map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap()).collect()
}
fn down() -> Raw { Raw { status: 500, ..Default::default() } }

#[test]
fn one_broken_series_does_not_stop_the_others() {
    let d = dir("broken");
    let two = [(BTC, "1h"), (ETH, "1h")];
    fill(&d.join("market"), &two, T0, 30);
    let m = d.join("market/binance/perp/BTC/1h/manifest.json");
    std::fs::write(&m, r#"{"generation": 3}"#).unwrap();             // it can be read but has no list — taking it for an empty store and writing anew would lose every bar
    let s = Series::new("binance", "perp", "BTC", "1h").unwrap();
    assert!(Store { root: d.join("market") }.read(&s).is_err());
    let w = open(d.clone(), registry(&d, &two), told, good);
    assert_eq!(w.s.count(), 1);
    assert!(outbox(&w).contains(BTC), "{}", outbox(&w));
    w.step();
    at(T0 + H + 8_000);
    w.step();
    assert_eq!(w.stat(&key(ETH, "1h"))["last_closed"].as_i64(), Some(T0));
    drop(w);
    let reg = registry(&d, &two[..1]);
    assert!(at_data::collect::Svc::open(Cfg { root: d.join("market"), registry: reg, ..Default::default() }, std::sync::Arc::new(at_data::door::Door::new(0.4, Box::new(|_, _| ()), now))).is_err(), "when not one can be opened it does not start");
}

#[test]
fn a_hole_inside_an_answer_is_told() {
    let w = world("gap", &[(BTC, "1m")], Some(T0), told, |u| if u.contains("klines") { ok(klines(u, &|t, c| (t != T0 + M).then_some(c))) } else { good(u) });
    w.step();
    at(T0 + 3 * M + 8_000);
    w.step();
    assert_eq!(w.stat(&key(BTC, "1m"))["last_closed"].as_i64(), Some(T0 + 2 * M));
    let a = w.s.alerts(now());
    assert!(a.iter().any(|x| x.contains("missing inside an exchange's answer: 1 so far")), "{a:?}");
}

/// An alert that could not be written has not been told — it goes out once the outbox can be written again.
#[test]
fn an_alert_that_could_not_be_left_is_tried_again() {
    let w = world("lostalert", &[(BTC, "1m")], Some(T0), told, |u| if u.contains("klines") { ok(klines(u, &|t, c| (t != T0 + M).then_some(c))) } else { good(u) });
    w.step();
    at(T0 + 3 * M + 8_000);
    w.step();
    std::fs::write(w.d.join("alert_outbox"), b"").unwrap();                 // a file in the outbox's place — nothing can be left there
    w.s.send(&w.s.alerts(now()));
    std::fs::remove_file(w.d.join("alert_outbox")).unwrap();
    at(now() + M);
    w.s.send(&w.s.alerts(now()));
    assert!(outbox(&w).contains("missing inside an exchange's answer"), "{:?}", outbox(&w));
    assert!(w.s.alerts(now()).is_empty(), "once noted it is not repeated");
}
/// A new series that only gets 200 + empty lists does not stay 'being fetched' for ever. It waits long enough for a first bar to close (one bar + 5 min).
#[test]
fn a_series_that_never_gets_a_bar_is_told() {
    let w = world("neverbar", &[(BTC, "1h")], None, told, |u| if u.contains("klines") { ok(json!([])) } else { good(u) });
    let run = |mins: i64| for _ in 0..mins * 6 { at(now() + 10_000); w.step(); };
    run(50);
    assert!(w.stat(&key(BTC, "1h"))["stale"] == false && w.s.alerts(now()).is_empty());
    run(20);
    assert_eq!(w.stat(&key(BTC, "1h"))["stale"], true);
    let a = w.s.alerts(now());
    assert!(a.iter().any(|x| x.contains("did not arrive at all")), "{a:?}");
}

#[test]
fn a_clock_that_cannot_be_read_is_told_and_untold() {
    static DEAD: AtomicBool = AtomicBool::new(false);
    let w = world("noclock", &[(BTC, "1h")], Some(T0), told, |u| if u.contains("/time") && DEAD.load(Relaxed) { down() } else { good(u) });
    let run = |mins: i64| for _ in 0..mins * 6 { at(now() + 10_000); w.step(); };
    run(5);
    assert!(!w.s.alerts(now()).iter().any(|x| x.contains("clock")));
    DEAD.store(true, Relaxed);
    run(5);
    assert!(!w.s.alerts(now()).iter().any(|x| x.contains("clock")), "a short time without a reading is not reported");
    run(7);
    let a = w.s.alerts(now());
    assert!(a.iter().any(|x| x.contains("could not read the exchange's clock")), "{a:?}");
    DEAD.store(false, Relaxed);
    run(2);
    assert!(w.s.alerts(now()).iter().any(|x| x.contains("cleared: noclock")));
}

#[test]
fn a_second_look_that_comes_back_short_is_not_a_clean_bill() {
    let w = world("short", &[(BTC, "1h")], Some(T0), told, |u| if u.contains("klines") { ok(klines(u, &|t, c| (t < T0 - 20 * H || t >= T0).then_some(c))) } else { good(u) });
    w.step();
    at(T0 + 61_000);
    w.step();
    let s = w.stat(&key(BTC, "1h"));
    assert!(s["last_error"].as_str().unwrap().contains("again") && s["last_error"].as_str().unwrap().contains("short answer"), "{s}");
}

#[test]
fn a_stock_that_keeps_failing_is_told() {
    let id = "US:XLE.EQ";
    let day = |d: i64| Day { day: cal::day(2026, 12, d), open: 9.0, high: 9.0, low: 9.0, close: 9.0, adj: 9.0, volume: Some(1) };
    let w = world("stockbad", &[(id, "1d")], None, |c| Cfg { files: Some(c.root.parent().unwrap().join("ohlcv")), ..told(c) }, |_| {
        let t: Vec<i64> = [22, 23].map(|d| cal::session(cal::day(2026, 12, d)).unwrap().0 / 1000).to_vec();
        ok(json!({"chart": {"error": null, "result": [{"meta": {"symbol": "XLE", "dataGranularity": "1d", "exchangeTimezoneName": "America/New_York"}, "timestamp": t,
            "indicators": {"quote": [{"open": [9, 9], "high": [9, 9], "low": [9, 9], "close": [9, 9], "volume": [1, 1]}], "adjclose": [{"adjclose": [9, 9]}]}}]}}))
    });
    std::fs::create_dir_all(w.d.join("ohlcv")).unwrap();
    equity::write_files(cal::NY, &w.d.join("ohlcv"), "XLE", &Daily { days: vec![day(21), day(22)], ..Default::default() }, T0).unwrap();      // the old file has the 21st but the answer does not → nothing written, an error
    for _ in 0..60 { at(now() + 1_000); w.step(); }
    let s = w.stat(&key(id, "1d"));
    assert!(s["errors_run"].as_u64() >= Some(3), "{s}");
    assert!(w.s.alerts(now()).iter().any(|x| x.contains("times in a row") && x.contains("old days are missing")));
}

#[test]
fn a_sudden_half_empty_price_list_is_not_the_whole_market() {
    static N: AtomicUsize = AtomicUsize::new(4);
    let w = world("half", &[(BTC, "1h")], Some(T0), same, |u| {
        if u.contains("fapi/v1/ticker/price?") { return ok(json!({"symbol": "DUSDT", "price": "7"})) }
        if u.contains("fapi/v1/ticker/price") { return ok(["AUSDT", "BUSDT", "CUSDT", "DUSDT"][..N.load(Relaxed)].iter().map(|s| json!({"symbol": s, "price": "4"})).collect()) }
        good(u)
    });
    let d = "BINANCE:DUSDT.PERP";
    w.s.poll_prices();
    assert_eq!(w.s.price(d), Ok((4.0, "all")));
    N.store(1, Relaxed);
    at(T0 + 5_000);
    w.s.poll_prices();
    assert_eq!(w.s.price(d), Ok((4.0, "all")), "a short answer does not overwrite the whole one before it");
    at(T0 + 20_000);
    w.s.poll_prices();
    assert_eq!(w.s.price(d), Ok((7.0, "rest")), "when it is old only that symbol is asked for — it is not 'no such symbol'");
    assert!(w.s.prices()["watch"]["binance_perp"]["last_error"].as_str().unwrap().contains("short answer"));
    N.store(3, Relaxed);
    at(T0 + 100_000);
    w.s.poll_prices();
    assert!(matches!(w.s.price(d), Err(No::Rejected(_))), "a symbol that is really gone");
    N.store(1, Relaxed);
    at(T0 + 100_000 + H + 1_000);
    w.s.poll_prices();
    assert!(matches!(w.s.price("BINANCE:BUSDT.PERP"), Err(No::Rejected(_))), "short for more than an hour means there really are fewer");
}
fn same<T>(x: T) -> T { x }

#[test]
fn an_exchange_rate_that_is_old_or_in_another_unit_is_not_used() {
    use arrow_array::{ArrayRef, Float64Array, TimestampNanosecondArray};
    let p = dir("fxold").join("KRW.parquet");
    let day = (T0 / D - 11) * D * 1_000_000;
    let b = arrow_array::RecordBatch::try_from_iter([("timestamp", std::sync::Arc::new(TimestampNanosecondArray::from(vec![day])) as ArrayRef), ("close", std::sync::Arc::new(Float64Array::from(vec![1465.0])))]).unwrap();
    let mut f = parquet::arrow::ArrowWriter::try_new(std::fs::File::create(&p).unwrap(), b.schema(), None).unwrap();
    f.write(&b).unwrap();
    f.close().unwrap();
    let w = world("fxold", &[(BTC, "1h")], Some(T0), |c| Cfg { fx: Some(p), ..told(c) }, |u| if u.contains("exchangerate-api") { ok(json!({"rates": {"KRW": 1.47}})) } else { down() });
    assert_eq!(w.s.fx()["source"], "constant", "a daily file of more than ten days, or an answer in another unit");
}

#[test]
fn an_empty_list_of_symbols_is_not_a_delisting() {
    for (p, v) in [(Place::BnPerp, json!({"symbols": []})), (Place::BnSpot, json!({})), (Place::OkxPerp, json!({"code": "0", "data": []}))] { assert!((p.exchange().unwrap().listing("X").unwrap().1)(&v).is_err(), "{p:?} {v}") }
    let w = world("nolist", &[(BTC, "1h")], Some(T0), same, |u| if u.contains("exchangeInfo") { ok(json!({"symbols": [], "timezone": "UTC"})) } else { good(u) });
    assert!(w.s.ensure(ETH, "1h").is_err_and(|e| e.contains("the check failed")));
}

#[test]
fn a_backup_of_nothing_is_a_failure_and_is_told() {
    let d = dir("nobackup");
    std::fs::create_dir_all(d.join("empty")).unwrap();
    assert!(snapshot::export(&d.join("empty"), &d.join("to"), T0, false).is_err());
    let w = world("badcopy", &[(BTC, "1h")], Some(T0), |c| Cfg { snapshot: Some(c.root.parent().unwrap().join("instruments.yaml/x")), ..told(c) }, good);      // no folder can be made below a file
    w.s.keep_house(T0 / D * D + 16 * M);
    assert!(outbox(&w).contains("cleaning up failed"), "{}", outbox(&w));
}

#[test]
fn a_registry_value_of_the_wrong_kind_does_not_start() {
    let d = dir("tick");
    let p = d.join("r.yaml");
    std::fs::write(&p, "instruments:\n- inst_id: BINANCE:BTCUSDT.PERP\n  tfs:\n  - 1h\n  tick_size: abc\n").unwrap();
    assert!(at_data::collect::Svc::open(Cfg { root: d.join("market"), registry: p, ..Default::default() }, std::sync::Arc::new(at_data::door::Door::new(0.4, Box::new(|_, _| ()), now))).is_err());
}

#[test]
fn a_stock_day_without_a_price_is_not_adjusted_into_infinity() {
    let day = |d: i64, close: f64| Day { day: cal::day(2026, 12, d), open: 9.0, high: 9.0, low: 9.0, close, adj: 9.0, volume: Some(1) };
    let d = dir("zero");
    assert_eq!(equity::write_files(cal::NY, &d, "XLE", &Daily { days: vec![day(21, 9.0), day(22, 0.0), day(23, f64::NAN)], ..Default::default() }, T0), Ok(1));
}

#[test]
fn the_stock_day_says_when_it_cannot_look() {
    let d = dir("nodays");
    let mut w = Days::new(d.clone(), None);
    let m = w.step(T0);
    assert!(m.len() == 1 && m[0].contains("rust"), "no spec folder does not mean nothing to do, it means not seeing: {m:?}");
    assert!(w.step(T0 + M).is_empty());
    std::fs::create_dir_all(d.join("rust")).unwrap();
    std::fs::write(d.join("rust/n.spec.json"), json!({"name": "n", "market": "US", "runtime": "rust", "account": "a", "state_path": "data/n.json", "data_dir": "data/x", "symbols": ["SPY"]}).to_string()).unwrap();
    let trade = |cost: Value| json!({"equity_curve": [["2099-01-01", 1.0]], "trades": [{"date": "2026-12-01", "ticker": "SPY", "side": "buy", "delta_usd": 10.0, "price": 5.0, "cost_usd": cost}]}).to_string();
    rusqlite::Connection::open(d.join("trades.db")).unwrap().execute_batch("CREATE TABLE x (a)").unwrap();
    std::fs::write(d.join("n.json"), trade(Value::Null)).unwrap();
    assert!(w.step(T0 + 2 * M).iter().any(|x| x.contains("trade 0")), "a trade of unknown cost is not written as 0");
    std::fs::write(d.join("n.json"), trade(json!(0.1))).unwrap();
    assert!(w.step(T0 + 3 * M).is_empty());
}

#[test]
fn a_file_we_cannot_open_is_not_a_missing_page() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("http");
    std::fs::write(d.join("shut"), "x").unwrap();
    std::fs::set_permissions(d.join("shut"), std::fs::Permissions::from_mode(0o000)).unwrap();
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap();
    std::thread::spawn(move || httpd::serve(l, Default::default(), |_, _| 0, move |q| httpd::Resp { status: 200, headers: vec![], body: httpd::Body::File(d.join(&q.path[1..]), 1) }));
    let get = |p: &str| { let mut s = std::net::TcpStream::connect(at).unwrap(); s.write_all(format!("GET /{p} HTTP/1.1\r\nHost: t\r\n\r\n").as_bytes()).unwrap(); let mut b = String::new(); s.read_to_string(&mut b).unwrap(); b[9..12].to_string() };
    assert_eq!([get("none"), get("shut")], ["404", "500"]);
}

/// The source shows a dividend days after the bar of its day (nine funds on 2026-12-21). It is put in once, however often the answer comes, and a split in between does not make it another one.
#[test]
fn a_dividend_that_comes_after_its_bar_is_still_recorded_once() {
    let days: Vec<i64> = (cal::day(2026, 12, 14)..=cal::day(2026, 12, 23)).filter(|d| cal::is_trading_day(*d)).collect();
    let (late, split) = (days[2], days[6]);
    let y = |n: usize, div: &[(i64, f64)], k: f64| Daily { days: days[..n].iter().map(|d| Day { day: *d, open: 9.0 / k, high: 9.0 / k, low: 9.0 / k, close: 9.0 / k, adj: 9.0 / k, volume: Some(1) }).collect(), dividends: div.to_vec(), splits: if k > 1.0 { vec![(split, k)] } else { vec![] } };
    let s = Series::new("us", "equity", "XLE", "1d").unwrap();
    let mut w = Store { root: dir("late_dividend") }.writer().unwrap();
    let mut go = |y: Daily| { let now = cal::session(y.days[y.days.len() - 1].day).unwrap().1 + 6 * 3_600_000; equity::store(&mut w, &s, &y, 0, now).unwrap(); w.actions(&s).unwrap().iter().map(|a| (a.open_time, a.dividend, a.split)).collect::<Vec<_>>() };
    let t = |d: i64| cal::session(d).unwrap().0;
    assert_eq!(go(y(4, &[], 1.0)), []);
    for n in [4, 5] { assert_eq!(go(y(n, &[(late, 0.5)], 1.0)), [(t(late), 0.5, 0.0)]) }                    // with no new bar, then with one
    let got = go(y(8, &[(late, 0.25)], 2.0));                                                               // the source now counts in today's shares
    assert_eq!(got.iter().filter(|a| a.1 > 0.0).collect::<Vec<_>>(), [&(t(late), 0.5, 0.0)], "{got:?}");
}

/// A first registration is 10 years long — written in parts, but nothing is left out and each dividend comes with its bar.
#[test]
fn a_long_first_fill_is_taken_in_parts() {
    let days: Vec<i64> = (cal::day(2026, 6, 1)..=cal::day(2026, 12, 23)).filter(|d| cal::is_trading_day(*d)).collect();
    let y = Daily { days: days.iter().map(|d| Day { day: *d, open: 9.0, high: 9.0, low: 9.0, close: 9.0, adj: 9.0, volume: Some(1) }).collect(), dividends: vec![(days[70], 0.5)], ..Default::default() };
    let s = Series::new("us", "equity", "XLE", "1d").unwrap();
    let mut w = Store { root: dir("parts") }.writer().unwrap();
    let mut got = vec![];
    for _ in 0..4 { got.push((equity::store(&mut w, &s, &y, 0, T0).unwrap().added, w.actions(&s).unwrap().len())) }
    assert_eq!(got, [(60, 0), (60, 1), (days.len() - 120, 1), (0, 1)]);
    let at: Vec<i64> = days.iter().map(|d| cal::session(*d).unwrap().0).collect();
    assert_eq!(w.read(&s).unwrap().iter().map(|r| r.open_time).collect::<Vec<_>>(), at);
    let (k, nine) = (key("US:XLE.EQ", "1d"), vec![9; at.len()]);
    let v = json!({"chart": {"error": null, "result": [{"meta": {"symbol": "XLE", "dataGranularity": "1d", "exchangeTimezoneName": "America/New_York"}, "timestamp": at.iter().map(|t| t / 1000).collect::<Vec<_>>(),
        "indicators": {"quote": [{"open": nine, "high": nine, "low": nine, "close": nine, "volume": nine}], "adjclose": [{"adjclose": nine}]}}]}});
    let w = world("parts2", &[(&k.0, "1d")], None, same, move |_| ok(v.clone()));
    w.step();
    assert_eq!(w.stat(&k)["appended"], at.len(), "{}", w.stat(&k));
}
