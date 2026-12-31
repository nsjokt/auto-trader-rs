//! The rules of collection — time is run through with a fake exchange and a fake clock.
mod common;
use at_data::{collect::Cfg, door::Raw, store::{Series, Store}};
use common::*;
use serde_json::{json, Value};
use std::sync::{atomic::{AtomicBool, AtomicI64, Ordering::Relaxed}, Arc};

const BTC: &str = "BINANCE:BTCUSDT.PERP";
const ETH: &str = "OKX:ETHUSDT.PERP";
fn same<T>(x: T) -> T { x }

#[test]
fn a_bar_is_asked_three_seconds_after_it_closes_and_the_open_one_is_never_stored() {
    let (b, e) = (key(BTC, "1h"), key(ETH, "2h"));
    let w = world("close", &[(BTC, "1h"), (ETH, "2h")], Some(T0), same, good);
    at(T0 + H - 60_000);
    for _ in 0..4 { w.step(); }
    let n = w.asked();
    at(T0 + H + 2_800);
    assert_eq!((w.step(), w.asked() - n), (vec![], 0));
    at(T0 + H + 8_000);
    let u = w.step();
    assert!(u.len() == 1 && u[0].contains("symbol=BTCUSDT") && u[0].ends_with(&format!("startTime={T0}&limit=3")), "{u:?}");      // only what is missing
    assert_eq!(w.bars(&b).last().unwrap(), &json!([T0, px(T0), px(T0), px(T0), px(T0), 10.0, 0]));      // the running bar (T0+1h) does not go in
    assert_eq!(w.step(), Vec::<String>::new());                      // what has come is not asked again
    at(T0 + 2 * H + 8_000);
    assert_eq!(w.step().len(), 2);
    assert_eq!((w.bars(&e).last().unwrap()[0].as_i64(), w.stat(&e)["last_closed"].as_i64(), w.stat(&b)["appended"].as_u64()), (Some(T0), Some(T0), Some(2)));
    let kept = Store { root: w.d.join("market") }.read(&Series::new("okx", "perp", "ETH", "2h").unwrap()).unwrap();
    assert_eq!((kept.len(), kept[30].open_time, kept[30].source.as_str(), kept[30].ingested_at), (31, T0, "rest", T0 + 2 * H + 8_000));
}

/// A bar that was still running when asked is not final, however late the answer comes.
#[test]
fn a_bar_that_closed_while_the_answer_travelled_is_not_taken() {
    let w = world("travel", &[(BTC, "1m")], Some(T0), same, |u| { let r = good(u); if u.contains("klines") { at(now() + 4_500) } r });
    w.step();
    at(T0 + M + 58_900);                                             // the minute T0 is closed, T0+1min is running → the answer arrives at T0+2min+3.4s
    w.step();
    assert_eq!(w.bars(&key(BTC, "1m")).last().unwrap()[0], T0);
}

/// 60 bars close at once and, whatever the exchange answers, the weight per minute stays under the cap for an hour.
#[test]
fn whatever_the_exchange_answers_an_hour_stays_under_our_share() {
    let names: Vec<String> = (0..60).map(|i| format!("BINANCE:S{i}USDT.PERP")).collect();
    let series: Vec<(&str, &str)> = names.iter().enumerate().map(|(i, n)| (n.as_str(), if i < 20 { "1m" } else { "1h" })).collect();
    let heavy = |s: &[(i64, String)]| {
        let v: Vec<(i64, i64)> = s.iter().filter(|x| x.1.contains("klines")).map(|x| (x.0, match int(&x.1, "limit").unwrap() { ..=99 => 1, ..=499 => 2, _ => 5 })).collect();
        let (mut lo, mut sum, mut top) = (0, 0, 0);
        for (t, w) in &v { sum += w; while v[lo].0 <= t - M { sum -= v[lo].1; lo += 1 } top = top.max(sum) }
        (v.len(), top)
    };
    type Say = fn(&str) -> Raw;
    let cases: [(&str, i64, Say); 4] = [
        ("empty", 30, |u| if u.contains("klines") { ok(json!([])) } else { good(u) }),
        ("gated", 2_000, |u| if u.contains("klines") { ok(klines(u, &|t, c| Some(if t == T0 - 960 * M { c * 9.0 } else { c }))) } else { good(u) }),      // one jump in the middle of a page of 1,000 bars
        ("429", 30, |u| if u.contains("klines") { Raw { status: 429, body: b"{}".to_vec(), ..Default::default() } } else { good(u) }),
        ("fine", 30, good),
    ];
    for (what, back, say) in cases {
        at(T0);
        let d = dir(what);
        fill(&d.join("market"), &series, T0 - if what == "gated" { back * M } else { 0 }, 3);
        let w = open(d.clone(), registry(&d, &series), same, say);
        w.run(T0 + H + 30_000);
        let (n, top) = heavy(&w.sent.lock().unwrap());
        println!("{what}: {n} requests, highest weight in 1 minute {top}");
        assert!(top <= 960, "{what} {top}");
        match what {
            "429" => { let mut t: Vec<i64> = w.sent.lock().unwrap().iter().filter(|x| x.1.contains("klines")).map(|x| x.0).collect(); t.dedup(); assert!(t.len() <= 61 && t.windows(2).all(|x| x[1] - x[0] >= 60_000), "{t:?}") }      // after one batch sent together, nothing for a minute
            "fine" => assert!((0..60).all(|i| { let (id, tf) = series[i]; w.stat(&key(id, tf))["late"] == 0 && w.stat(&key(id, tf))["last_closed"] == if i < 20 { T0 + 59 * M } else { T0 } }), "{}", w.s.status()),
            _ => assert!(series.iter().all(|(id, tf)| w.stat(&key(id, tf))["appended"].as_u64() < Some(2_100))),
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[test]
fn a_wrong_clock_stops_the_venue_after_three_and_three_good_ones_bring_it_back() {
    static OFF: AtomicI64 = AtomicI64::new(0);
    let w = world("clock", &[(BTC, "1m")], Some(T0), same, |u| if u.contains("/time") { ok(json!({"serverTime": now() + OFF.load(Relaxed)})) } else { good(u) });
    let last = |w: &World| w.stat(&key(BTC, "1m"))["last_closed"].as_i64().unwrap();
    let run = |w: &World, mins: i64| { let to = now() + mins * M; while now() < to { at(now() + 1_000); w.step(); } };
    run(&w, 2);
    assert_eq!(last(&w), T0);
    OFF.store(-5_000, Relaxed);                                      // our clock is 5 s fast → final is judged by exchange time
    run(&w, 2);
    assert_eq!((w.s.venues()["binance_perp"]["paused"].as_bool(), w.s.venues()["binance_perp"]["drift_ms"].as_i64()), (Some(false), Some(-5_000)));
    let before = last(&w);
    run(&w, 3);
    assert_eq!(w.s.venues()["binance_perp"]["paused"], true);
    assert!(w.s.alerts(now()).iter().any(|x| x.contains("clock off by -5000ms")));
    let stuck = last(&w);
    run(&w, 2);
    assert!(stuck <= before + 2 * M && last(&w) == stuck);
    OFF.store(0, Relaxed);
    run(&w, 5);
    assert_eq!((w.s.venues()["binance_perp"]["paused"].as_bool(), last(&w)), (Some(false), now() - 2 * M));
    assert!(w.s.alerts(now()).iter().any(|x| x.contains("cleared: clock")));
}

#[test]
fn a_jump_is_held_until_a_person_says_it_is_real() {
    let k = key(BTC, "1m");
    let w = world("jump", &[(BTC, "1m")], Some(T0), same, |u| if u.contains("klines") { ok(klines(u, &|t, c| Some(if t >= T0 { c * 3.0 } else { c }))) } else { good(u) });
    w.step();
    at(T0 + M + 8_000);
    w.step();
    assert!(w.stat(&k)["last_closed"] == T0 - M && w.stat(&k)["last_error"].as_str().unwrap().contains("sudden jump"), "{}", w.stat(&k));
    assert!(w.s.alerts(now()).iter().any(|x| x.contains("1 bars rejected by the gate so far")));
    assert!(w.s.approve(&k, T0 + 1, "check").is_err());
    assert_eq!(w.s.approve(&key("BINANCE:XUSDT.PERP", "1m"), T0, "check").unwrap(), None);
    assert_eq!(w.s.approve(&k, T0, "a real jump").unwrap().unwrap()["approved"], json!([T0]));
    at(now() + 61_000);
    w.step();
    let b = w.bars(&k);
    assert_eq!((b[b.len() - 2][0].as_i64(), b[b.len() - 2][6].as_u64(), b[b.len() - 1][6].as_u64()), (Some(T0), Some(1), Some(0)));      // only that bar has the warning mark, and what is remembered equals what is stored
}

#[test]
fn a_value_the_exchange_changed_later_is_only_written_down() {
    let k = key(BTC, "1h");
    let w = world("again", &[(BTC, "1h")], Some(T0), same, |u| if u.contains("klines") { ok(klines(u, &|t, c| Some(if t == T0 - 5 * H { c + 1.0 } else { c }))) } else { good(u) });
    at(T0 + 30_000);
    w.step();
    w.step();
    assert!(w.stat(&k)["reverified"] == 0, "the first minute after the full hour is skipped");
    at(T0 + 61_000);
    let u = w.step();
    assert!(u.iter().any(|u| u.ends_with(&format!("startTime={}&limit=32", T0 - 30 * H))), "{u:?}");
    for _ in 0..3 { at(now() + H); w.step(); w.step(); }
    let s = w.stat(&k);
    assert_eq!((s["conflicts"].as_u64(), s["holes"].as_u64()), (Some(1), Some(0)));
    let kept = Store { root: w.d.join("market") }.read(&Series::new("binance", "perp", "BTC", "1h").unwrap()).unwrap();
    assert_eq!(kept.iter().find(|r| r.open_time == T0 - 5 * H).unwrap().close, px(T0 - 5 * H));
}

/// A hole found by the re-check also goes through the gate: a value far from its neighbours is not stored but told.
#[test]
fn a_hole_is_filled_by_the_hourly_look_only_if_it_fits_its_neighbours() {
    static BAD: AtomicBool = AtomicBool::new(true);
    let k = key(BTC, "1h");
    let day = T0 / D * D;                                            // only 00, 02 and 03 h are stored (01 h is missing)
    let d = dir("hole");
    for (to, n) in [(day + H, 1), (day + 4 * H, 2)] { fill(&d.join("market"), &[(BTC, "1h")], to, n) }
    let w = open(d.clone(), registry(&d, &[(BTC, "1h")]), same, move |u| if u.contains("klines") { ok(klines(u, &|t, c| Some(if t == day + H && BAD.load(Relaxed) { c * 5.0 } else { c }))) } else { good(u) });
    at(T0 + 61_000);
    for _ in 0..3 { w.step(); }
    let s = w.stat(&k);
    assert!(s["rejected"] == 1 && s["last_error"].as_str().unwrap().contains("sudden jump") && w.bars(&k).len() == 3, "{s}");
    BAD.store(false, Relaxed);
    at(T0 + H + 62_000);
    for _ in 0..3 { w.step(); }
    assert_eq!(w.bars(&k).iter().map(|b| (b[0].as_i64().unwrap() - day) / H).collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
}

#[test]
fn a_late_bar_keeps_its_day_open_and_the_day_locks_once_passed() {
    static HOLD: AtomicBool = AtomicBool::new(true);
    let day = (T0 / D + 1) * D;                                      // the next midnight
    let k = key(BTC, "1h");
    let w = world("day", &[(BTC, "1h")], Some(day - H), same, move |u| if u.contains("klines") { ok(klines(u, &|t, c| (!HOLD.load(Relaxed) || t < day - H).then_some(c))) } else { good(u) });
    at(day - 1_000);
    w.run(day + 25_000);
    w.s.keep_house(day + 6 * M);
    let locked = || serde_json::from_slice::<Value>(&std::fs::read(w.d.join("market/binance/perp/BTC/1h/manifest.json")).unwrap()).unwrap()["files"][&format!("day/{}.parquet", at_data::calendar::iso(day / D - 1))]["locked"] == true;
    assert!(!locked());                                              // the 23 h bar has not come yet
    HOLD.store(false, Relaxed);
    w.run(day + 40_000);
    let s = w.stat(&k);
    assert_eq!((s["last_closed"].as_i64(), s["late"].as_u64(), s["lost"].as_u64()), (Some(day - H), Some(1), Some(0)));
    assert!(locked());
}

#[test]
fn new_series_are_checked_filled_kept_across_restarts_and_dropped_when_idle() {
    let say = |u: &str| if u.contains("instId=NO-USDT") { ok(json!({"code": "51001", "data": [], "msg": "Instrument ID does not exist"})) } else if u.contains("exchangeInfo?symbol=") { good("x") } else if u.contains("exchangeInfo") { ok(json!({"symbols": [{"symbol": "NEWUSDT", "status": "TRADING"}, {"symbol": "OLDUSDT", "status": "SETTLING"}]})) } else { good(u) };
    let w = world("auto", &[(BTC, "1h")], Some(T0), same, say);
    at(T0 + 10_000);
    for (id, tf) in [("BINANCE:OLDUSDT.PERP", "1h"), ("BINANCE:NOPEUSDT.PERP", "1h"), ("UPBIT:KRW-XRP.SPOT", "1h"), ("OKX:ETHUSDT.PERP", "8h"), ("junk", "1h"), ("BINANCE:NEWUSDT.PERP", "7h")] { assert!(w.s.ensure(id, tf).is_err(), "{id}") }
    assert_eq!(w.sent.lock().unwrap().iter().filter(|x| x.1.ends_with("exchangeInfo")).count(), 1);      // the 1.2 MB list once an hour
    for id in ["OKX:NOUSDT.PERP", "BINANCE:NOUSDT.SPOT"] { assert!(w.s.ensure(id, "1h").unwrap_err().contains("has no"), "{id}") }
    let k = key("BINANCE:NEWUSDT.PERP", "1h");
    assert_eq!(w.s.ensure(&k.0, &k.1), Ok(false));
    for _ in 0..4 { w.step(); }
    assert_eq!((w.s.ensure(&k.0, &k.1), w.stat(&k)["appended"].as_u64(), w.stat(&k)["auto"].as_bool()), (Ok(true), Some(1999), Some(true)));
    let saved = std::fs::read_to_string(w.d.join("market/auto_registry.json")).unwrap();
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!((saved[0]["spec"]["venue_symbol"].as_str(), saved[0]["seed"].as_i64()), (Some("NEW/USDT:USDT"), Some(now() - 2000 * H)));
    let (d, reg) = (w.d.clone(), w.d.join("instruments.yaml"));
    drop(w);
    let w = open(d, reg, same, say);
    assert_eq!(w.bars(&k).len(), 5);
    w.s.keep_house(now() + 13 * D);
    assert_eq!(w.s.count(), 2);
    w.s.keep_house(now() + 15 * D);
    assert_eq!(w.s.count(), 1);
}

#[test]
fn at_most_twenty_new_series_a_minute() {
    let w = world("flood", &[(BTC, "1h")], Some(T0), same, |u| if u.contains("exchangeInfo") { ok(json!({"symbols": (0..300).map(|i| json!({"symbol": format!("N{i}USDT"), "status": "TRADING"})).collect::<Vec<_>>()})) } else { good(u) });
    at(T0);
    let add = |from: usize, n: usize| (from..from + n).filter(|i| w.s.ensure(&format!("BINANCE:N{i}USDT.PERP"), "1h").is_ok()).count();
    assert_eq!(add(0, 25), 20);
    for m in 1..10 { at(T0 + m * 61_000); add(m as usize * 20, 20); }
    at(T0 + H);
    assert_eq!((w.s.count(), w.s.ensure("BINANCE:N299USDT.PERP", "1h").unwrap_err()), (201, "limit of automatic registrations 200".into()));
}

/// OKX answers only for the window asked — an empty window before the listing does not stop it.
#[test]
fn empty_windows_before_listing_are_stepped_over() {
    let listed = T0 / D * D - 40 * D;
    let w = world("listed", &[(ETH, "1d")], None, same, move |u| if u.contains("candles") { ok(okx(u, listed)) } else { good(u) });
    at(T0 + H + 5_000);
    for _ in 0..30 { at(now() + 2_100); w.step(); }                   // let our share of the exchange's limit (requests per 2 s) fill up again
    let s = w.stat(&key(ETH, "1d"));
    assert_eq!((s["appended"].as_u64(), s["last_closed"].as_i64()), (Some(40), Some(T0 / D * D - D)), "{s}");
}

#[test]
fn an_exchange_that_blocks_us_is_reported_once_and_when_it_ends() {
    let w = world("blocked", &[(BTC, "1m")], Some(T0), |c| Cfg { state: Some(c.root.parent().unwrap().into()), ..c }, |u| if u.contains("klines") { Raw { status: 418, retry_after: Some(120), body: br#"{"code":-1003,"msg":"banned"}"#.to_vec(), ..Default::default() } } else { good(u) });
    w.step();
    at(T0 + M + 8_000);
    w.step();
    let a = w.s.alerts(now());
    assert!(a.iter().any(|x| x.contains("binance_perp blocked by the exchange") && x.contains("banned")), "{a:?}");
    assert_eq!((w.s.alerts(now() + 1_000), w.s.venues()["binance_perp"]["paused"].as_bool()), (vec![], Some(true)));
    let n = w.sent.lock().unwrap().len();
    w.run(T0 + 3 * M);
    assert_eq!(w.sent.lock().unwrap().len(), n);                     // nothing goes out, not even the clock question
    at(T0 + M + 129_000);
    assert!(w.s.alerts(now()).iter().any(|x| x.contains("cleared: rest")));
    w.s.send(&a);
    let f = std::fs::read_dir(w.d.join("alert_outbox")).unwrap().next().unwrap().unwrap().path();
    let v: Value = serde_json::from_slice(&std::fs::read(f).unwrap()).unwrap();
    assert!(v["level"] == "info" && v["text"].as_str().unwrap().contains("banned"));
}


/// One daily US bar fills both the store and the engine file. A day Yahoo does not give yet is asked for only at growing intervals.
#[test]
fn a_stock_day_goes_to_the_store_and_to_the_engine_file() {
    use at_data::venue::us as cal;
    static READY: AtomicBool = AtomicBool::new(false);
    let days: Vec<i64> = (cal::day(2026, 12, 1)..=cal::day(2026, 12, 24)).filter(|d| cal::is_trading_day(*d)).collect();
    let all = days.clone();
    let id = "US:XLE.EQ";
    let w = world("stock", &[(id, "1d")], None, |c| Cfg { files: Some(c.root.parent().unwrap().join("ohlcv")), ..c }, move |u| {
        assert!(u.contains("/chart/XLE?"));
        let d: Vec<&i64> = all.iter().filter(|d| READY.load(Relaxed) || **d < cal::day(2026, 12, 24)).collect();
        let col = |x: f64| d.iter().map(|d| x + (**d % 5) as f64).collect::<Vec<_>>();
        ok(json!({"chart": {"error": null, "result": [{"meta": {"symbol": "XLE", "dataGranularity": "1d", "exchangeTimezoneName": "America/New_York"}, "timestamp": d.iter().map(|d| cal::session(**d).unwrap().0 / 1000).collect::<Vec<_>>(),
            "indicators": {"quote": [{"open": col(90.0), "high": col(92.0), "low": col(88.0), "close": col(91.0), "volume": d.iter().map(|_| 5).collect::<Vec<_>>()}], "adjclose": [{"adjclose": col(91.0)}]}}]}}))
    });
    let k = key(id, "1d");
    let close = cal::session(cal::day(2026, 12, 24)).unwrap().1 + cal::CLOSE_DELAY_MS;      // 12/24 closes at 13:00
    at(close - 1_000);
    assert_eq!((w.step().len(), w.step().len(), w.bars(&k).len()), (1, 0, 5));
    at(close);
    while now() < close + 2 * H { at(now() + 1_000); w.step(); }
    assert!((8..30).contains(&w.asked()), "{}", w.asked());          // two hours with nothing: 1, 2, 4 … 512, 600 s
    READY.store(true, Relaxed);
    at(now() + 600_000);
    w.step();
    assert_eq!(w.bars(&k).last().unwrap()[0].as_i64(), Some(cal::session(cal::day(2026, 12, 24)).unwrap().0));
    let (f, _) = at_runtime::data::read_open_close(&w.d.join("ohlcv/XLE_1d.parquet")).unwrap();
    assert_eq!((f.len(), f.last().unwrap().0.as_str()), (days.len(), "2026-12-24"));
    std::fs::remove_file(w.d.join("ohlcv/XLE_1d.parquet")).unwrap();      // the store is full, but with the engine file missing it is fetched again
    let (d, reg) = (w.d.clone(), w.d.join("instruments.yaml"));
    drop(w);
    let n = Arc::new(AtomicI64::new(0));
    let m = n.clone();
    let w = open(d, reg, |c| Cfg { files: Some(c.root.parent().unwrap().join("ohlcv")), ..c }, move |_| { m.fetch_add(1, Relaxed); ok(json!({})) });
    w.step();
    assert_eq!(n.load(Relaxed), 1);
}

#[test]
fn a_bad_registry_does_not_start() {
    for bad in ["instruments: []\n", "instruments:\n- inst_id: BINANCE:BTCUSDT.PERP\n  tfs:\n  - 7h\n", "instruments:\n- inst_id: BYBIT:BTCUSDT.PERP\n  tfs:\n  - 1h\n", "instruments:\n- inst_id: OKX:BTCUSDT.PERP\n  tfs:\n  - 8h\n"] {
        let d = dir("bad");
        let p = d.join("r.yaml");
        std::fs::write(&p, bad).unwrap();
        assert!(at_data::collect::Svc::open(Cfg { root: d.join("market"), registry: p, ..Default::default() }, Arc::new(at_data::door::Door::new(0.4, Box::new(|_, _| ()), now))).is_err(), "{bad}");
    }
    let real = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/instruments.yaml");
    let listed = std::fs::read_to_string(&real).unwrap().matches("\n- inst_id: ").count();
    let w = open(dir("real"), real, same, good);
    assert!(listed > 0);
    assert_eq!(w.s.count(), listed, "not one symbol of the registry is left out silently");
}

/// An answer without a new bar, or with every bar stopped by the gate, is of no use — it is asked again only at growing intervals, not every 0.2 s.
#[test]
fn an_answer_that_stores_nothing_is_asked_again_more_and_more_slowly() {
    let k = key("BINANCE:BTCUSDT.PERP", "1h");
    let cases: [(&str, fn(i64, f64) -> Option<f64>); 2] = [("none", |t, c| (t < T0).then_some(c)), ("sudden jump", |t, c| Some(if t == T0 { c * 9.0 } else { c }))];
    for (what, alter) in cases {
        at(T0);
        let w = world("slower", &[(&k.0, "1h")], Some(T0), same, move |u| if u.contains("klines") { ok(klines(u, &alter)) } else { good(u) });
        w.step();
        at(T0 + H + 8_000);
        let n = w.asked();
        w.run(T0 + H + 5 * M);
        assert_eq!(w.stat(&k)["last_closed"].as_i64(), Some(T0 - H), "{what}");
        assert!((5..=30).contains(&(w.asked() - n)), "{what} {} times in 5 minutes", w.asked() - n);
    }
}

/// The bot (at-runtime/src/store.rs) does not read a series that has corrections — writing one stops the trading of that symbol. Until the bot can read corrections, nothing in operation may write one.
#[test]
fn nothing_in_production_writes_a_correction() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (mut dirs, mut seen, mut found) = (["core", "engines", "exchanges", "scripts", "dashboard", ".claude/skills", "rust"].map(|d| root.join(d)).to_vec(), 0, vec![]);
    while let Some(d) = dirs.pop() {
        let Ok(all) = std::fs::read_dir(&d) else { continue };      // the Python folders may be gone
        for p in all.map(|e| e.unwrap().path()) {
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            if p.is_dir() { if !["target", "tests", "node_modules", "__pycache__"].contains(&name.as_str()) { dirs.push(p) } continue }
            if ![".py", ".rs", ".sh"].iter().any(|x| name.ends_with(x)) { continue }
            seen += 1;
            let t = String::from_utf8_lossy(&std::fs::read(&p).unwrap()).to_string();
            if t.contains(".correct(") || t.matches("\"corrections.jsonl\"").count() > 0 && !["store.rs", "store.py", "snapshot.rs", "snapshot.py", "client.py"].contains(&name.as_str()) { found.push(p) }
        }
    }
    assert!(seen > 50 && found.is_empty(), "{seen} {found:?}");
}
