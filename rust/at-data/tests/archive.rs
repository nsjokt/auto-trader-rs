//! Data joined every day: old rows stay, the same time takes the new value, a failure is tried again an hour later. The answers are shortened from ones received on 2026-12-26.
mod common;
use at_data::{archive::{merge, Archive}, door::{Door, Raw}};
use at_runtime::data::read_cols;
use common::{arg, at, dir, int, now, ok, D, H, M};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// 2026-12-23 (Wed) 23:30 UTC — after the session
const T: i64 = 1_798_068_600_000;
const COINS: [&str; 8] = ["ETH", "SOL", "BTC", "XRP", "DOGE", "ADA", "AVAX", "LINK"];
const STOCKS: [&str; 14] = ["SPY", "QQQ", "IWM", "TLT", "AAPL", "MSFT", "NVDA", "AMZN", "GOOGL", "META", "TSLA", "JPM", "XOM", "LLY"];

/// A file the old collector left (nothing is joined where there is no file, so it must exist first).
fn old(p: PathBuf, t: &str, cols: &[&str], utc: bool, rows: &[(i64, f64)]) {
    use arrow_array::{ArrayRef, Float64Array, RecordBatch, TimestampNanosecondArray};
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let time = TimestampNanosecondArray::from_iter_values(rows.iter().map(|r| r.0 * 1_000_000));
    let mut c: Vec<(&str, ArrayRef)> = vec![(t, if utc { Arc::new(time.with_timezone("UTC")) } else { Arc::new(time) })];
    for n in cols { c.push((n, Arc::new(Float64Array::from_iter_values(rows.iter().map(|r| r.1))))) }
    let b = RecordBatch::try_from_iter(c).unwrap();
    let mut w = parquet::arrow::ArrowWriter::try_new(std::fs::File::create(p).unwrap(), b.schema(), None).unwrap();
    w.write(&b).unwrap();
    w.close().unwrap();
}
fn rows(p: &Path, t: &str, v: &str) -> Vec<(i64, f64)> {
    let mut c = read_cols(p, &[t, v]).unwrap().into_iter();
    c.next().unwrap().i().unwrap().into_iter().map(|t| t / 1_000_000).zip(c.next().unwrap().f().unwrap()).collect()
}
const OHLCV: [&str; 5] = ["open", "high", "low", "close", "volume"];
fn world(name: &str) -> PathBuf {
    let d = dir(name);
    old(d.join("fx/KRW_X_1d.parquet"), "timestamp", &OHLCV[..4], false, &[(T.div_euclid(D) * D - 900 * D, 1100.0), (T.div_euclid(D) * D - D, 1.0)]);
    let paid: Vec<(i64, f64)> = [400].into_iter().chain((120..=260).rev()).map(|k| (T - T % (8 * H) - k * 8 * H, 9.0)).collect();      // one 133 days ago, then no gap from 87 to 40 days ago
    for c in COINS { old(d.join(format!("futures/OKX_{c}USDT_funding.parquet")), "timestamp", &["rate"], false, &paid) }
    for s in STOCKS { for iv in ["1m", "5m", "1h"] { old(d.join(format!("us_intraday/{s}_{iv}.parquet")), "open_time", &OHLCV, true, &[(T - 800 * D, 5.0)]) } }
    d
}
fn chart(u: &str, t: Vec<i64>, close: Vec<Value>) -> Value {
    let sym = u.split("/chart/").nth(1).unwrap().split('?').next().unwrap();
    let n = close.len();
    json!({"chart": {"error": null, "result": [{"meta": {"symbol": sym, "dataGranularity": arg(u, "interval").unwrap()}, "timestamp": t.iter().map(|t| t / 1000).collect::<Vec<_>>(),
        "indicators": {"quote": [{"open": close, "high": close, "low": close, "close": close, "volume": vec![7; n]}]}}]}})
}
/// The dollar rate under another name.
fn long_name(u: &str, d: i64, name: &str) -> Option<Value> {
    u.contains("KRW=X").then(|| { let mut v = chart(u, vec![d - D, d], vec![json!(1336.25), json!(1331.5)]); v["chart"]["result"][0]["meta"]["symbol"] = json!(name); v })
}
/// All bars of the 12/23 session (14:30–21:00 UTC): the first is 700, then 702, 703 … One 1m bar is empty, and the closing row (21:00) and the present row come mixed in.
fn session(iv: &str) -> (Vec<i64>, Vec<Value>) {
    let (o, step) = (T.div_euclid(D) * D + 14 * H + 30 * M, match iv { "1m" => M, "5m" => 5 * M, _ => H });
    let n = (6 * H + 30 * M + step - 1) / step;
    let mut v: (Vec<i64>, Vec<Value>) = (0..n).map(|i| (o + i * step, if i == 1 && iv == "1m" { Value::Null } else { json!(700 + if i == 0 { 0 } else { 1 + i % 50 }) })).unzip();
    v.0.extend([o + 6 * H + 30 * M, now() - 30_000]);
    v.1.extend([json!(703.0), json!(704.0)]);
    v
}
/// Every answer takes 6 seconds (so that the door's limit per minute is passed).
fn exchange(u: &str) -> Raw {
    at(now() + 6_000);
    if u.contains("KRW=X") {      // 12/22 (Tue), 12/23 (Wed), the summer day 6/30 comes stamped 23:00 of the day before, 12/19 (Sat)
        let day = T.div_euclid(D) * D;
        return ok(chart(u, vec![day - 177 * D - H, day - 4 * D, day - D, day, day + 22 * H], vec![json!(1300.0), json!(1.0), json!(1336.25), Value::Null, json!(1332.5)]));
    }
    if u.contains("yahoo") { let (t, c) = session(arg(u, "interval").unwrap()); return ok(chart(u, t, c)) }
    let to = int(u, "after").unwrap_or(i64::MAX).min(T - T % (8 * H) + 1);      // OKX funding: every 8 hours, 100 at a time going back
    let from = (to - 1).div_euclid(8 * H) * 8 * H;
    ok(json!({"code": "0", "data": (0..100).map(|k| from - k * 8 * H).map(|t| json!({"instId": arg(u, "instId").unwrap(), "fundingTime": t.to_string(), "fundingRate": "0.5", "realizedRate": if t % (16 * H) == 0 { "0.0001" } else { "" }})).collect::<Vec<_>>()}))
}
fn door(answer: impl Fn(&str) -> Raw + Send + Sync + 'static) -> (Door, Arc<Mutex<Vec<String>>>) {
    let sent: Arc<Mutex<Vec<String>>> = Default::default();
    let log = sent.clone();
    (Door::new(1.0, Box::new(move |urls, each| for (i, u) in urls.iter().enumerate() { log.lock().unwrap().push(u.clone()); each(i, answer(u)) }), now), sent)
}

#[test]
fn a_day_is_joined_to_the_old_files() {
    at(T);
    let d = world("day");
    let (door, sent) = door(exchange);
    let mut a = Archive::new(d.clone());
    assert_eq!(a.step(&door), [""; 0]);
    let day = T.div_euclid(D) * D;
    let fx = d.join("fx/KRW_X_1d.parquet");
    assert_eq!(rows(&fx, "timestamp", "close"), [(day - 900 * D, 1100.0), (day - 177 * D, 1300.0), (day - D, 1336.25), (day, 1332.5)]);      // old rows stay, the same day takes the new value, no weekend row
    let f = rows(&d.join("futures/OKX_LINKUSDT_funding.parquet"), "timestamp", "rate");
    let last = T - T % (8 * H);
    assert_eq!((f.len(), f[0], f.last().unwrap().0), (262, (last - 400 * 8 * H, 9.0), last), "{:?}", &f[..3]);      // fetched only back to the old last one (two pages = 200)
    assert!(f[62..].iter().all(|(t, r)| *r == if t % (16 * H) == 0 { 0.0001 } else { 0.5 }));      // the realized rate, or the announced one where there is none
    let o = day + 14 * H + 30 * M;
    let x = d.join("us_intraday/LLY_1m.parquet");
    let c = rows(&x, "open_time", "close");
    assert_eq!((c.len(), &c[..3], c.last().unwrap().0), (1 + 389, &[(T - 800 * D, 5.0), (o, 700.0), (o + 2 * M, 703.0)][..], o + 389 * M));      // the closing row, rows outside the session and empty rows are not bars
    assert_eq!(rows(&x, "open_time", "volume")[1].1, 7.0);
    assert!(sent.lock().unwrap().iter().any(|u| u.contains("/SPY?") && u.contains("interval=1h") && (int(u, "period2").unwrap() - int(u, "period1").unwrap()) == 729 * 86_400));
    let n = sent.lock().unwrap().len();
    assert_eq!(n, 1 + 8 * 2 + 14 * 3);
    a.step(&door);
    assert_eq!(sent.lock().unwrap().len(), n);                               // once a day
    at(day + D + 11 * M);
    a.step(&door);
    let more: Vec<String> = sent.lock().unwrap()[n..].to_vec();
    assert!(more.len() == 8 && more.iter().all(|u| u.contains("okx")), "{more:?}");      // at 00:10 = funding only, one page down to what we already have
}

#[test]
fn a_bar_still_forming_is_not_kept() {
    let o = T.div_euclid(D) * D + 14 * H + 30 * M;
    at(o + 2 * H + 30 * M);
    let d = world("forming");
    Archive::new(d.clone()).step(&door(exchange).0);
    assert_eq!(rows(&d.join("us_intraday/SPY_1h.parquet"), "open_time", "close").last().unwrap(), &(o + H, 702.0));
    assert!((o + 2 * H + 20 * M..o + 2 * H + 30 * M).contains(&rows(&d.join("us_intraday/SPY_5m.parquet"), "open_time", "close").last().unwrap().0));
}

#[test]
fn a_failure_is_told_once_and_tried_again_in_an_hour() {
    at(T);
    let d = world("fail");
    for f in ["SPY_1m", "QQQ_5m"] { std::fs::remove_file(d.join(format!("us_intraday/{f}.parquet"))).unwrap() }
    std::fs::write(d.join("fx/KRW_X_1d.parquet"), b"broken").unwrap();
    let (door, sent) = door(|u| if u.contains("BTC") { at(now() + 6_000); ok(json!({"code": "0", "data": []})) } else { exchange(u) });
    let mut a = Archive::new(d.clone());
    let m = a.step(&door);
    assert!(m.len() == 3 && m[0].contains("KRW_X_1d") && m[1].contains("BTC funding: empty answer") && m[2].contains("failed for 2") && m[2].contains("SPY_1m"), "{m:?}");
    assert!(!sent.lock().unwrap().iter().any(|u| u.contains("/SPY?") && u.contains("interval=1m")));      // with no file to join to, it does not even ask
    assert!(!d.join("us_intraday/SPY_1m.parquet").exists() && std::fs::read(d.join("fx/KRW_X_1d.parquet")).unwrap() == b"broken");      // creates no file and does not overwrite an old one it cannot read
    assert_eq!(rows(&d.join("us_intraday/LLY_1h.parquet"), "open_time", "close").len(), 8);      // one failure does not stop the rest
    assert_eq!(rows(&d.join("futures/OKX_BTCUSDT_funding.parquet"), "timestamp", "rate").len(), 142);
    let n = sent.lock().unwrap().len();
    a.step(&door);
    assert_eq!(sent.lock().unwrap().len(), n);
    at(now() + H);
    old(d.join("us_intraday/SPY_1m.parquet"), "open_time", &OHLCV, true, &[(T - 800 * D, 5.0)]);
    assert!(a.step(&door).iter().all(|x| !x.contains("intraday")) && !d.join("us_intraday/QQQ_5m.parquet").exists() && sent.lock().unwrap().len() > n);      // what still fails is not told again on the same day
    assert_eq!(rows(&d.join("us_intraday/SPY_1m.parquet"), "open_time", "close").len(), 390);
}

#[test]
fn a_value_that_is_missing_stays_missing() {
    let d = world("nan");
    let p = d.join("us_intraday/SPY_1m.parquet");
    assert_eq!(merge(&p, "open_time", &OHLCV, true, vec![(T, vec![f64::NAN, 2.0, 1.0, 1.5, 0.0])]).unwrap(), 2);
    assert!(rows(&p, "open_time", "open")[1].1.is_nan() && rows(&p, "open_time", "close")[1].1 == 1.5);
    assert!(at_runtime::data::read_candles(&p).is_err());                    // the replay does not use a bar without open, high or low
}

/// OKX never gives settlements older than three months again — a hole left in silence could not be filled any more.
#[test]
fn a_funding_answer_that_stops_early_leaves_a_hole_that_is_told_and_filled_later() {
    static CUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    at(T);
    let d = world("fhole");
    let (door, _) = door(|u| if u.contains("LINK") && u.contains("after") && CUT.load(std::sync::atomic::Ordering::Relaxed) { at(now() + 6_000); ok(json!({"code": "0", "data": []})) } else { exchange(u) });
    let mut a = Archive::new(d.clone());
    let m = a.step(&door);
    assert!(m.len() == 1 && m[0].contains("LINK funding") && m[0].contains("is missing"), "{m:?}");
    let f = || rows(&d.join("futures/OKX_LINKUSDT_funding.parquet"), "timestamp", "rate").len();
    assert_eq!(f(), 242, "what came is kept");
    CUT.store(false, std::sync::atomic::Ordering::Relaxed);
    at(now() + H);
    a.step(&door);
    assert_eq!(f(), 262, "fetched again from the gap on");
}

#[test]
fn an_answer_that_is_old_short_or_in_another_unit_is_told() {
    let day = T.div_euclid(D) * D;
    let fail = |name: &str, f: fn(&str, i64) -> Option<Value>| {
        at(T);
        let d = world(name);
        let (door, _) = door(move |u| { let r = exchange(u); f(u, day).map_or(r, ok) });
        (Archive::new(d.clone()).step(&door).join(" / "), d)
    };
    let fx = |m: &str| m.contains("USD/KRW") && !m.contains("intraday") && !m.contains("funding");
    // 12-31: the same rate came back under its long name, and the rate file stood still for an hour
    let (m, d) = fail("fxname", |u, d| long_name(u, d, "USDKRW=X"));
    assert!(!fx(&m) && rows(&d.join("fx/KRW_X_1d.parquet"), "timestamp", "close").iter().any(|r| r.1 == 1331.5), "the long name of the same rate: {m}");
    let (m, _) = fail("fxother", |u, d| long_name(u, d, "JPYKRW=X"));
    assert!(fx(&m), "another rate: {m}");
    let (m, _) = fail("fxempty", |u, _| u.contains("KRW=X").then(|| chart(u, vec![], vec![])));
    assert!(fx(&m), "empty answer: {m}");
    let (m, _) = fail("fxstop", |u, d| u.contains("KRW=X").then(|| chart(u, vec![d - 8 * D], vec![json!(1300.0)])));
    assert!(fx(&m), "stopped eight days ago: {m}");
    let (m, d) = fail("fxunit", |u, d| u.contains("KRW=X").then(|| chart(u, vec![d], vec![json!(1.39)])));
    assert!(fx(&m) && rows(&d.join("fx/KRW_X_1d.parquet"), "timestamp", "close").iter().all(|r| r.1 != 1.39), "another unit is not written: {m}");
    let (m, _) = fail("cut", |u, _| u.contains("/XOM?").then(|| { let (t, c) = session(arg(u, "interval").unwrap()); let n = t.len() - 3; chart(u, t[..n].to_vec(), c[..n].to_vec()) }));
    assert!(m.contains("failed for 3") && m.contains("XOM"), "the last bar is missing: {m}");
    let (m, _) = fail("thin", |u, _| u.contains("/XOM?").then(|| { let (t, c) = session(arg(u, "interval").unwrap()); (t, c) }).map(|(t, mut c)| { for x in &mut c[1..4] { *x = Value::Null } chart(u, t, c) }));
    assert!(m.contains("failed for 1") && m.contains("XOM 1h"), "three of seven bars are missing: {m}");
    let (m, _) = fail("fold", |u, d| u.contains("instId=SOL").then(|| json!({"code": "0", "data": [{"instId": "SOL-USDT-SWAP", "fundingTime": (d - 41 * D).to_string(), "fundingRate": "0.1", "realizedRate": ""}]})));
    assert!(m.contains("SOL funding"), "only old settlements came: {m}");
    let (m, _) = fail("fnocode", |u, _| u.contains("instId=SOL").then(|| json!({"data": []})));
    assert!(m.contains("SOL funding: odd answer shape"), "an answer without the sign of success is not 'no settlement' (the door stops a rejection code first): {m}");
    let (m, d) = fail("fother", |u, d| u.contains("instId=SOL").then(|| json!({"code": "0", "data": [{"instId": "BTC-USDT-SWAP", "fundingTime": d.to_string(), "fundingRate": "0.1", "realizedRate": ""}]})));
    assert!(m.contains("SOL funding") && rows(&d.join("futures/OKX_SOLUSDT_funding.parquet"), "timestamp", "rate").iter().all(|r| r.1 != 0.1), "the answer for another symbol is not written: {m}");
}
