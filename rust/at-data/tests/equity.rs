//! Yahoo's answer → engine files and store. The answer is a real one (XLK, received 2026-12-26), shortened and edited by hand.
use at_data::equity::*;
use at_data::store::{Series, Store};
use at_data::venue::{us as cal, Place};
use at_runtime::data::{read_dividends, read_open_close};
use serde_json::{json, Value};
use std::path::PathBuf;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("at_data_eq_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn open(m: i64, d: i64) -> i64 { cal::session(cal::day(2026, m, d)).unwrap().0 }
fn after(m: i64, d: i64) -> i64 { cal::session(cal::day(2026, m, d)).unwrap().1 + cal::CLOSE_DELAY_MS }
/// The market's source reads its own answer.
fn url(sym: &str, now: i64) -> Result<String, String> { us().source().url(sym, now) }
fn parse(s: &dyn at_data::venue::Stocks, base: &str, v: &Value) -> Result<Daily, String> { s.source().read(s, base, v) }
fn us() -> &'static dyn at_data::venue::Stocks { Place::Us.stocks().unwrap() }
fn xlk() -> Series { Series::new("us", "equity", "XLK", "1d").unwrap() }

/// 12/18 (Fri) – 12/23 (Wed). 12/21 ex-dividend 0.5 (only the adjusted closes before it are × 0.995), 2:1 split on 12/22 (prices are already in today's number of shares).
fn answer() -> Value {
    let ts: Vec<i64> = [18, 21, 22, 23].iter().map(|d| open(12, *d) / 1000).collect();
    json!({"chart": {"error": null, "result": [{
        "meta": {"symbol": "XLK", "dataGranularity": "1d", "exchangeTimezoneName": "America/New_York"}, "timestamp": ts,
        "indicators": {"quote": [{"open": [100.0, 99.0, 101.0, 102.0], "high": [102.0, 101.0, 103.0, 104.0], "low": [98.0, 98.0, 100.0, 101.0], "close": [100.0, 100.0, 102.0, 103.0], "volume": [1000, 2000, 3000, 4000]}],
                       "adjclose": [{"adjclose": [99.5, 100.0, 102.0, 103.0]}]},
        "events": {"dividends": {"b": {"date": ts[1], "amount": 0.3}, "a": {"date": ts[1], "amount": 0.2}}, "splits": {"x": {"date": ts[2], "numerator": 2.0, "denominator": 1.0, "splitRatio": "2:1"}}}
    }]}})
}
fn quote<'a>(v: &'a mut Value, k: &str) -> &'a mut Value { &mut v["chart"]["result"][0]["indicators"]["quote"][0][k] }
fn put(v: &Value, d: &PathBuf, now: i64) -> Result<usize, String> { parse(us(), "XLK", v).and_then(|y| write_files(cal::NY, d, "XLK", &y, now)) }

#[test]
fn engine_file_is_adjusted_for_dividends_and_carries_the_unit() {
    let d = dir("file");
    assert_eq!(put(&answer(), &d, after(12, 23)), Ok(4));
    let (rows, unit) = read_open_close(&d.join("XLK_1d.parquet")).unwrap();
    assert_eq!(rows, [("2026-12-18".to_string(), (99.5, 99.5)), ("2026-12-21".into(), (99.0, 100.0)), ("2026-12-22".into(), (101.0, 102.0)), ("2026-12-23".into(), (102.0, 103.0))]);
    assert_eq!(unit, Some(2.0));
    assert_eq!(read_dividends(&d.join("XLK_div.parquet")).unwrap(), [("2026-12-21".to_string(), 0.5)]);      // two on one day are added up — the wallet is paid once a day
    let all = at_runtime::data::read_candles(&d.join("XLK_1d.parquet")).unwrap();
    assert_eq!((all[0].high, all[0].low, all[0].volume), (102.0 * 0.995, 98.0 * 0.995, 1000.0));
    let mut no = answer();                                                                                     // a symbol without dividends or splits (SPY has no split)
    no["chart"]["result"][0].as_object_mut().unwrap().remove("events");
    let e = dir("noev");
    put(&no, &e, after(12, 23)).unwrap();
    assert_eq!(read_open_close(&e.join("XLK_1d.parquet")).unwrap().1, Some(1.0));
}

/// The engine is told to go on once the price file shows the day → the dividend must be there before that.
#[test]
fn dividends_are_on_disk_before_the_price_file() {
    let d = dir("order");
    std::fs::create_dir(d.join("XLK_1d.parquet")).unwrap();                  // make the price file impossible to write
    assert!(put(&answer(), &d, after(12, 23)).is_err() && read_dividends(&d.join("XLK_div.parquet")).unwrap().len() == 1);
}

#[test]
fn unfinished_or_empty_days_are_not_bars() {
    let d = dir("days");
    let mut v = answer();
    (quote(&mut v, "open")[1], quote(&mut v, "open")[0]) = (json!(0.0), json!(null));
    v["chart"]["result"][0]["indicators"]["adjclose"][0]["adjclose"][2] = json!(null);
    assert_eq!(put(&v, &d, after(12, 23) - 1), Ok(2));                       // the 23rd = before close + 30 min, the 22nd = no close
    let (rows, _) = read_open_close(&d.join("XLK_1d.parquet")).unwrap();
    assert!(rows.len() == 2 && rows.iter().all(|r| r.1 .0.is_nan()), "{rows:?}");   // an open of 0 or none is missing, not 0
    // During the session today comes as two rows — the later one is the present value
    let mut v = answer();
    v["chart"]["result"][0]["timestamp"][3] = json!(open(12, 22) / 1000 + 3600);
    assert_eq!(parse(us(), "XLK", &v).unwrap().days.iter().map(|d| d.close).collect::<Vec<_>>(), [100.0, 100.0, 103.0]);
}

#[test]
fn answers_that_do_not_fit_are_refused() {
    let r = |f: &dyn Fn(&mut Value)| { let mut v = answer(); f(&mut v["chart"]["result"][0]); parse(us(), "XLK", &v).map(|_| ()).unwrap_err() };
    assert!(parse(us(), "XLE", &answer()).unwrap_err().contains("another symbol"));
    assert!(r(&|v| v["meta"]["dataGranularity"] = json!("1mo")).contains("not daily bars of"));
    assert!(r(&|v| v["indicators"]["adjclose"] = json!([{}])).contains("price column"));      // an answer without adjusted closes
    assert!(r(&|v| v["timestamp"].as_array_mut().unwrap().truncate(3)).contains("differ in length"));
    assert!(r(&|v| v["timestamp"][0] = v["timestamp"][3].clone()).contains("out of order"));
    assert!(r(&|v| v["events"]["splits"]["x"]["denominator"] = json!(0.0)).contains("splits"));
    assert!(parse(us(), "XLK", &json!({"chart": {"result": null, "error": {"code": "Not Found", "description": "No data found"}}})).unwrap_err().contains("No data found"));
    assert!(url("X/../Y", 0).is_err() && url("XLK", 1_798_000_000_000).unwrap().contains("/XLK?period1=0&period2=1798000000&interval=1d"));
}

/// The seam: an answer that lacks old days, or whose split record and prices disagree, does not change the old file.
#[test]
fn an_answer_that_does_not_join_the_old_file_changes_nothing() {
    let d = dir("seam");
    let now = after(12, 23);
    put(&answer(), &d, after(12, 22)).unwrap();
    let old = || (std::fs::read(d.join("XLK_1d.parquet")).unwrap(), std::fs::read(d.join("XLK_div.parquet")).unwrap());
    let before = old();
    let mut lost = answer();
    lost["chart"]["result"][0]["indicators"]["adjclose"][0]["adjclose"][1] = json!(null);
    assert!(put(&lost, &d, now).unwrap_err().contains("1 old days are missing from the answer (2026-12-21"));
    let mut noev = answer();                                                 // only the split record is missing → unit 1
    noev["chart"]["result"][0]["events"].as_object_mut().unwrap().remove("splits");
    assert!(put(&noev, &d, now).unwrap_err().contains("split record"));
    let mut half = answer();                                                 // only the prices were halved first
    let half_of = |x: &mut Value| x.as_array_mut().unwrap().iter_mut().for_each(|p| *p = json!(p.as_f64().unwrap() / 2.0));
    half_of(&mut half["chart"]["result"][0]["indicators"]["adjclose"][0]["adjclose"]);
    assert!(put(&half, &d, now).unwrap_err().contains("split record"));
    assert!(old() == before);
    half["chart"]["result"][0]["events"]["splits"]["y"] = json!({"date": open(12, 23) / 1000, "numerator": 2.0, "denominator": 1.0});      // once the record is there too, it is a real split
    put(&half, &d, now).unwrap();
    assert_eq!(read_open_close(&d.join("XLK_1d.parquet")).unwrap().1, Some(4.0));
    std::fs::write(d.join("XLK_1d.parquet"), b"broken").unwrap();            // a broken old file is replaced by the new one
    assert_eq!(put(&answer(), &d, now), Ok(4));
}

#[test]
fn the_store_keeps_real_prices_and_split_days_are_not_jumps() {
    let d = dir("store");
    let mut w = Store { root: d.clone() }.writer().unwrap();
    let y = parse(us(), "XLK", &answer()).unwrap();
    let a = store(&mut w, &xlk(), &y, open(12, 18), after(12, 21)).unwrap();
    assert_eq!((a.added, a.why.as_str()), (2, ""));
    let r = w.read(&xlk()).unwrap();
    assert_eq!((r[0].open_time, r[0].open, r[0].close, r[0].base_vol), (open(12, 18), 200.0, 200.0, 500.0));      // before the split: the true price and number of shares of that time
    assert_eq!(store(&mut w, &xlk(), &y, open(12, 18), after(12, 23)).unwrap().added, 2);
    let r = w.read(&xlk()).unwrap();
    assert_eq!(r.iter().map(|r| (r.close, r.flag)).collect::<Vec<_>>(), [(200.0, 0), (200.0, 0), (102.0, 0), (103.0, 0)]);
    assert_eq!(w.actions(&xlk()).unwrap().iter().map(|a| (a.open_time, a.dividend, a.split)).collect::<Vec<_>>(), [(open(12, 21), 0.5, 0.0), (open(12, 22), 0.0, 2.0)]);
    assert_eq!(store(&mut w, &xlk(), &y, open(12, 18), after(12, 23)).unwrap(), Default::default());              // calling it again adds nothing
    assert_eq!(w.actions(&xlk()).unwrap().len(), 2);
    let mut v = answer();
    quote(&mut v, "volume")[3] = json!(null);                                // a partly empty row is stopped, not filled with 0
    let mut w = Store { root: dir("store2") }.writer().unwrap();
    let mut go = |v: &Value| store(&mut w, &xlk(), &parse(us(), "XLK", v).unwrap(), open(12, 18), after(12, 23)).unwrap();
    let a = go(&v);
    assert!((a.added, a.rejected) == (3, 0), "the whole days before it are stored: {a:?}");
    let a = go(&v);
    assert!((a.added, a.rejected) == (0, 1) && a.why.contains("empty value"), "{a:?}");
    for k in ["open", "high", "low", "close"] { quote(&mut v, k)[3] = json!(null) }                                // a wholly empty row = a bar we did not get
    assert_eq!(go(&v), Default::default());
    assert_eq!(go(&answer()).added, 1);                                      // corrected by the source: it follows on
    v["chart"]["result"][0]["events"]["splits"]["x"]["date"] = json!((cal::day(2026, 12, 20) * cal::DAY_MS + 15 * 3_600_000) / 1000);
    assert!(parse(us(), "XLK", &v).unwrap().raw(us(), 0, after(12, 23)).unwrap_err().contains("a day without a bar"));
}

#[test]
fn one_answer_feeds_both_places_and_neither_blocks_the_other() {
    let d = dir("keep");
    let mut w = Store { root: d.join("market") }.writer().unwrap();
    let go = |w: &mut at_data::store::Writer, v: &Value, now: i64| { let (f, s) = keep(w, &xlk(), Some(&d), "XLK", &parse(us(), "XLK", v).unwrap(), 0, now); (f, s.map(|a| (a.added, a.rejected))) };
    assert_eq!(go(&mut w, &answer(), after(12, 22)), (Ok(3), Ok((3, 0))));
    let mut v = answer();
    quote(&mut v, "high")[3] = json!(90.0);                          // the high is below the low — the store's gate stops it, the engine file is written
    assert_eq!(go(&mut w, &v, after(12, 23)), (Ok(4), Ok((0, 1))));
    let mut v = answer();
    v["chart"]["result"][0]["events"]["splits"] = json!({});         // the split record is missing — the engine file is refused, the store takes it
    let (f, s) = go(&mut w, &v, after(12, 23));
    assert!(f.unwrap_err().contains("split record") && s == Ok((1, 0)), "{s:?}");
    let y = parse(us(), "XLK", &answer()).unwrap();
    assert_eq!(keep(&mut w, &xlk(), None, "XLK", &y, 0, after(12, 23)), (Ok(0), Ok(Default::default())));      // a symbol without engine files
}

/// A malformed bar: while it may still be corrected the file has it (the store waits), after 30 days it is in neither. A good bar never leaves the file.
#[test]
fn a_bar_the_store_has_given_up_leaves_the_file_too() {
    for (broken, gone) in [(3, "2026-12-23"), (1, "2026-12-21")] {      // the last bar of the file · one in the middle
        let d = dir("givenup");
        let mut v = answer();
        quote(&mut v, "high")[broken] = json!(97.0);
        assert_eq!(put(&v, &d, after(12, 23)), Ok(4));
        let later = after(12, 23) + 30 * cal::DAY_MS;
        let mut w = Store { root: d.join("market") }.writer().unwrap();
        let (file, kept) = keep(&mut w, &xlk(), Some(&d), "XLK", &parse(us(), "XLK", &v).unwrap(), 0, later);
        assert_eq!((file, kept.map(|a| (a.added, a.rejected))), (Ok(3), Ok((3, if broken == 3 { 0 } else { 1 }))));
        let days: Vec<String> = read_open_close(&d.join("XLK_1d.parquet")).unwrap().0.into_iter().map(|r| r.0).collect();
        assert_eq!(days, w.read(&xlk()).unwrap().iter().map(|r| cal::iso(cal::ny_day(r.open_time))).collect::<Vec<_>>());
        assert!(days.len() == 3 && !days.contains(&gone.to_string()));
    }
    let d = dir("goodbar");
    let mut v = answer();
    assert_eq!(put(&v, &d, after(12, 23)), Ok(4));
    let old = std::fs::read(d.join("XLK_1d.parquet")).unwrap();
    quote(&mut v, "high")[0] = json!(97.0);
    assert!(put(&v, &d, after(12, 23) + 30 * cal::DAY_MS).unwrap_err().contains("1 old days are missing from the answer (2026-12-18"));
    assert_eq!(std::fs::read(d.join("XLK_1d.parquet")).unwrap(), old);
}

/// For a one-time comparison (normally not run): really fetches from Yahoo and makes the engine files and a store (market/) in AT_OUT.
#[test]
#[ignore = "network"]
fn make_real_files() {
    let d = PathBuf::from(std::env::var("AT_OUT").unwrap());
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let mut w = Store { root: d.join("market") }.writer().unwrap();
    for s in ["SPY", "TLT", "XLB", "XLE", "XLF", "XLI", "XLK", "XLP", "XLU", "XLV", "XLY"] {
        let y = at_runtime::direct::curl(&url(s, now).unwrap()).and_then(|v| parse(us(), s, &v)).unwrap();
        let ser = Series::new("us", "equity", s, "1d").unwrap();
        println!("{s} {:?} {:?}", write_files(cal::NY, &d, s, &y, now), store(&mut w, &ser, &y, 1_483_228_800_000, now));
    }
}
