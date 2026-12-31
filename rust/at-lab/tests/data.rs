//! Data check (at-lab data) — does it never call stale, missing or faulty data sound.
use arrow_array::{ArrayRef, Float64Array, RecordBatch, TimestampNanosecondArray};
use at_lab::data::{check, load, table, Item, No};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const DAY: f64 = 86400.0;
const H: f64 = 3600.0;
const NOW: f64 = 20_000.0 * DAY;
type Bar = (f64, [f64; 5]);

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("at-lab-data-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    for x in ["ohlcv", "futures"] { std::fs::create_dir_all(d.join(x)).unwrap() }
    d
}
fn put(p: PathBuf, cols: Vec<(&str, ArrayRef)>) {
    let b = RecordBatch::try_from_iter(cols).unwrap();
    let mut w = parquet::arrow::ArrowWriter::try_new(std::fs::File::create(p).unwrap(), b.schema(), None).unwrap();
    w.write(&b).unwrap();
    w.close().unwrap();
}
fn time(t: Vec<f64>) -> ArrayRef { Arc::new(TimestampNanosecondArray::from(t.into_iter().map(|t| (t * 1e9) as i64).collect::<Vec<_>>())) }
fn write(p: PathBuf, l: &[Bar]) {
    let col = |i: usize| Arc::new(Float64Array::from(l.iter().map(|b| b.1[i]).collect::<Vec<_>>())) as ArrayRef;
    put(p, vec![("open_time", time(l.iter().map(|b| b.0).collect())), ("open", col(0)), ("high", col(1)), ("low", col(2)), ("close", col(3)), ("volume", col(4))]);
}
fn pay(p: PathBuf, t: Vec<f64>) { let n = t.len(); put(p, vec![("timestamp", time(t)), ("rate", Arc::new(Float64Array::from(vec![0.0001; n])) as ArrayRef)]) }
/// n bars that end at `end`.
fn bars(n: usize, step: f64, end: f64) -> Vec<Bar> { (0..n).map(|i| (end - (n - i) as f64 * step, [10.0, 11.0, 9.0, 10.0, 1.0])).collect() }
fn l(s: &str) -> Vec<String> { s.split(',').filter(|x| !x.is_empty()).map(String::from).collect() }
fn look(d: &Path, venues: &str, markets: &str, coins: &str, tfs: &str) -> Vec<Item> { check(d, [&l(venues), &l(markets), &l(coins), &l(tfs)], 2, NOW).unwrap() }
fn of<'a>(v: &'a [Item], place: &str, base: &str) -> &'a Item { v.iter().find(|i| i.place == place && i.base == base).unwrap_or_else(|| panic!("{place} {base} missing: {v:?}")) }

#[test]
fn old_missing_and_broken_files_are_told_apart() {
    let d = dir("states");
    let f = |b: &str| d.join(format!("ohlcv/{b}USDT_1d.parquet"));
    write(f("BTC"), &bars(9, DAY, NOW + DAY));                                      // the last bar is not finished yet
    write(f("ETH"), &bars(9, DAY, NOW - 3.0 * DAY));
    write(f("DEAD"), &bars(9, DAY, NOW - 900.0 * DAY));                             // delisted — no failure unless chosen
    let mut hole = bars(9, DAY, NOW);
    hole.drain(3..5);
    write(f("HOLE"), &hole);
    let v = look(&d, "binance", "spot", "", "1d");
    let got = |b: &str| { let i = of(&v, "binance/spot 1d", b); (i.state, i.fails(), i.gone) };
    assert_eq!([got("BTC"), got("ETH"), got("SOL"), got("DEAD"), got("HOLE")], [("ok", false, 0), ("stale", true, 0), ("none", true, 0), ("stale", false, 0), ("ok", false, 2)]);
    assert_eq!((of(&v, "binance/spot 1d", "BTC").end, of(&v, "binance/spot 1d", "ETH").end), (NOW, NOW - 3.0 * DAY));
    assert!(of(&v, "binance/spot 1d", "ETH").why.contains("3.0 days") && of(&v, "binance/spot 1d", "SOL").end.is_nan());
    let t = table(&v);
    assert!(t.contains("| binance/spot 1d | 2 others | | 2 | ok 1 · stale 1 · none 0 |") && t.contains("| SOL | unknown |"), "{t}");
    // A file saved before its last bar closed is said to be one (it is no failure)
    let saved = |b: &str, t: f64| std::fs::File::options().append(true).open(f(b)).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(t)).unwrap();
    saved("BTC", NOW - H);
    saved("ETH", NOW - 3.0 * DAY);
    saved("DEAD", NOW - 900.5 * DAY);
    let v = look(&d, "binance", "spot", "", "1d");
    let got = |b: &str| { let i = of(&v, "binance/spot 1d", b); (i.cut, i.fails()) };
    assert_eq!([got("BTC"), got("ETH"), got("DEAD"), got("HOLE")], [(true, false), (false, true), (true, false), (false, false)]);
    let t = table(&v);
    assert!(t.contains("ohlcv/BTCUSDT_1d.parquet · the last bar was saved before it closed |") && t.contains("saved before it closed 1 |"), "{t}");
    // A chosen symbol fails even when it has stopped for good
    let v = look(&d, "binance", "spot", "DEAD,HOLE", "1d");
    assert_eq!((v.len(), of(&v, "binance/spot 1d", "DEAD").fails(), of(&v, "binance/spot 1d", "HOLE").fails()), (2, true, false));
    std::fs::remove_dir_all(d).unwrap();
}

/// A fault fails in files not chosen too, by the same judgement with which at-lab refuses that cell.
#[test]
fn every_defect_fails_wherever_it_is() {
    let d = dir("defects");
    let good = bars(9, DAY, NOW);
    let with = |i: usize, k: usize, x: f64| { let mut b = good.clone(); b[i].1[k] = x; b };
    let mut twice = good.clone();
    twice[4].0 = twice[3].0;
    let mut back = good.clone();
    back.swap(3, 4);
    let mut odd = good.clone();
    odd[4].0 += H;
    let mut two = with(2, 2, -1.0);
    two[5].1[4] = f64::NAN;
    let cases = [("ZERO", with(4, 0, 0.0), 1), ("NEG", with(4, 2, -1.0), 1), ("NAN", with(4, 3, f64::NAN), 1), ("HIGH", with(4, 1, 9.5), 1), ("LOW", with(4, 2, 10.5), 1), ("VOL", with(4, 4, -1.0), 1), ("TWICE", twice, 1), ("BACK", back, 1), ("ODD", odd, 2), ("TWO", two, 2)];
    for (n, b, _) in &cases { write(d.join(format!("ohlcv/{n}USDT_1d.parquet")), b) }
    write(d.join("ohlcv/NONEUSDT_1d.parquet"), &[]);
    write(d.join("ohlcv/SOONUSDT_1d.parquet"), &bars(1, DAY, NOW + DAY));
    std::fs::write(d.join("ohlcv/JUNKUSDT_1d.parquet"), "PAR1 half").unwrap();
    let v = look(&d, "binance", "spot", "", "1d");
    for (n, _, count) in &cases {
        let i = of(&v, "binance/spot 1d", n);
        assert!(i.state == "defect" && i.fails() && !i.judged && i.why.starts_with(&format!("{count} places")), "{i:?}");
    }
    for n in ["NONE", "SOON", "JUNK"] { let i = of(&v, "binance/spot 1d", n); assert!(i.state == "defect" && i.fails(), "{i:?}") }
    for n in cases.iter().map(|c| c.0).chain(["NONE", "SOON", "JUNK"]) { assert!(matches!(load(&d, ("binance", "spot", n), "1d", "", NOW), Err(No::Bad(_))), "{n}") }
    std::fs::remove_dir_all(d).unwrap();
}

/// Without a file of that interval, or with closes only, it looks at the short bars at-lab would read instead. Funding too for perpetuals.
#[test]
fn it_looks_at_the_file_the_cell_will_read() {
    let d = dir("reads");
    let fut = |n: &str| d.join(format!("futures/{n}.parquet"));
    write(fut("BTCUSDT_1h_fut"), &bars(50, H, NOW));
    put(fut("BTCUSDT_1d_fut"), vec![("open_time", time(vec![NOW - DAY])), ("close", Arc::new(Float64Array::from(vec![1.0])) as ArrayRef)]);
    let eights = |end: f64| (0..9).map(|i| end - (8 - i) as f64 * 8.0 * H).collect::<Vec<_>>();
    pay(fut("BTCUSDT_funding_full"), eights(NOW));
    let v = look(&d, "binance", "perp", "BTC", "1d");
    assert_eq!((of(&v, "binance/perp 1d", "BTC").file.as_str(), v.len(), v.iter().any(Item::fails)), ("futures/BTCUSDT_1h_fut.parquet", 2, false), "{v:?}");
    let fund = |t: Vec<f64>| { pay(fut("BTCUSDT_funding_full"), t); let v = look(&d, "binance", "perp", "BTC", "1d"); let i = of(&v, "binance/perp funding", "BTC").clone(); (i.state, i.fails()) };
    assert_eq!([fund(eights(NOW - 2.9 * DAY)), fund(eights(NOW - 3.1 * DAY))], [("ok", false), ("stale", true)]);
    let mut gap = eights(NOW);
    gap.remove(4);
    assert_eq!([fund(gap), fund(vec![])], [("defect", true), ("defect", true)]);
    // An exchange without its own funding history = missing, and the threshold differs by exchange
    write(d.join("ohlcv/OKX_BTC_USDT_SWAP_1H.parquet"), &bars(50, H, NOW - 2.1 * DAY));
    write(d.join("ohlcv/BYBIT_BTCUSDT_1h.parquet"), &bars(50, H, NOW - 6.9 * DAY));
    let v = look(&d, "okx,bybit", "", "BTC", "1h");
    let s = |p: &str| of(&v, p, "BTC").state;
    assert_eq!([s("okx/perp 1h"), s("bybit/perp 1h"), s("okx/perp funding")], ["stale", "ok", "none"]);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_wrong_question_is_not_a_clean_answer() {
    let d = dir("ask");
    let no = |v: &str, m: &str, t: &str| check(&d, [&l(v), &l(m), &[], &l(t)], 1, NOW).is_err();
    assert!(no("binanec", "", "") && no("binance,okxx", "", "") && no("", "swap", "") && no("", "", "3h") && no("upbit", "perp", ""));
    assert!(check(&d.join("none"), [&[], &[], &[], &[]], 1, NOW).is_err());
    assert!(check(&d, [&[], &[], &[], &[]], 1, NOW).unwrap().iter().all(Item::fails), "empty folder = nothing there");
    std::fs::remove_dir_all(d).unwrap();
}
