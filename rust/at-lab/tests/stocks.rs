//! Daily stock bars in the lab: prices without splits and dividends, a missing trading day stops, no fill on a halted day, the country's costs.
use at_data::calendar::{day, iso, DAY_MS};
use at_data::query::Action;
use at_data::snapshot::export;
use at_data::store::{Row, Series, Store};
use at_lab::data::{check, load, No, Sym};
use at_lab::sim::{simulate, Fill, Signals, PLAIN};
use std::path::{Path, PathBuf};

const DAY: f64 = 86400.0;
/// 2026-12-24 noon UTC: both markets have finished the 23rd, neither the 24th.
fn now() -> f64 { day(2026, 12, 24) as f64 * DAY + 43_200.0 }
fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("at-lab-stocks-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    for x in ["ohlcv", "futures"] { std::fs::create_dir_all(d.join("data").join(x)).unwrap() }
    d
}
fn opens(s: &Series, from: i64) -> Vec<i64> { s.calendar().unwrap().opens(from * DAY_MS, day(2026, 12, 23) * DAY_MS + DAY_MS - 1) }
/// A store with these closes (from 2026-12-01, one per trading day) and its copy, as the running service makes it. Volume 0 = halted.
fn kept(d: &Path, venue: &str, base: &str, closes: &[(f64, f64)], acts: &[(usize, f64, f64)]) -> Vec<i64> {
    let s = Series::new(venue, "equity", base, "1d").unwrap();
    let t: Vec<i64> = opens(&s, day(2026, 12, 1)).into_iter().take(closes.len()).collect();
    let mut w = Store { root: d.join("store") }.writer().unwrap();
    w.add_actions(&s, &acts.iter().map(|(i, dividend, split)| Action { open_time: t[*i], dividend: *dividend, split: *split }).collect::<Vec<_>>(), (now() * 1000.0) as i64).unwrap();
    let ms = (now() * 1000.0) as i64;
    let rows = t.iter().zip(closes).map(|(t, (c, v))| Row { open_time: *t, open: *c, high: *c, low: *c, close: *c, base_vol: *v, quote_vol: None, source: "test".into(), ingested_at: ms, gate_version: 0, flag: 0 }).collect();
    let a = w.append(&s, rows, 0.01, ms).unwrap();
    assert_eq!((a.added, a.rejected), (closes.len(), 0), "{}", a.why);
    w.settle(&s, ms).unwrap();
    t
}
fn copy(d: &Path) -> PathBuf { export(&d.join("store"), &d.join("data/market_snapshot"), (now() * 1000.0) as i64, false).unwrap(); d.join("data") }
fn read(data: &Path, venue: &str, base: &str) -> Result<Sym, No> { load(data, (venue, "equity", base), "1d", "", now()) }
fn bad(r: Result<Sym, No>, words: &[&str]) { match r { Err(No::Bad(e)) => assert!(words.iter().all(|w| e.contains(w)), "{e}"), x => panic!("{x:?}") } }

/// 2:1 on the third day, a dividend of 1 (in today's shares) on the second and of 1 on the fourth. The first is 2 in the shares of its own day.
#[test]
fn splits_and_dividends_leave_no_jump_and_the_dividend_is_in_the_shares_of_its_day() {
    for (venue, base) in [("us", "SPY"), ("kr", "005930")] {
        let d = dir(&format!("adjust_{venue}"));
        kept(&d, venue, base, &[(100.0, 5.0), (98.0, 5.0), (49.0, 10.0), (48.0, 10.0), (48.0, 10.0)], &[(1, 1.0, 0.0), (2, 0.0, 2.0), (3, 1.0, 0.0)]);
        let s = read(&copy(&d), venue, base).unwrap();
        for x in &s.sig.c { assert!((x - 48.0).abs() < 1e-9, "{venue}: held through, it earned nothing and lost nothing — {:?}", s.sig.c) }
        assert_eq!(s.sig.v, [10.0; 5]);
        assert!(s.print.contains("5 bars") && s.print.contains("split") && s.print.contains("dividend"), "{}", s.print);
    }
}

#[test]
fn bars_are_dated_by_the_exchange_and_the_next_bar_is_the_next_trading_day() {
    let d = dir("dates");
    for (v, b) in [("us", "SPY"), ("kr", "005930")] { kept(&d, v, b, &[(10.0, 1.0); 6], &[]); }
    let data = copy(&d);
    for (v, b) in [("us", "SPY"), ("kr", "005930")] {
        let s = read(&data, v, b).unwrap();
        assert_eq!(s.sig.t.iter().map(|t| iso((t / DAY) as i64)).collect::<Vec<_>>(), ["2026-12-01", "2026-12-02", "2026-12-03", "2026-12-04", "2026-12-07", "2026-12-08"], "{v}");
        assert_eq!((s.next.clone(), s.per), (vec![1, 2, 3, 4, 5, 6], 1));
        // on 2026-12-04 at noon UTC Korea has closed that day, New York has not opened
        let early = load(&data, (v, "equity", b), "1d", "", day(2026, 12, 4) as f64 * DAY + 43_200.0).unwrap();
        assert_eq!(early.sig.t.len(), if v == "kr" { 4 } else { 3 }, "{v}");
    }
}

/// A bar taken out (a correction) leaves a trading day without a bar: nothing may be measured over it.
#[test]
fn a_missing_trading_day_stops_and_is_named() {
    for (venue, base) in [("us", "SPY"), ("kr", "069500")] {
        let d = dir(&format!("hole_{venue}"));
        let t = kept(&d, venue, base, &[(10.0, 1.0); 6], &[]);
        assert!(read(&copy(&d), venue, base).is_ok());
        Store { root: d.join("store") }.writer().unwrap().correct(&Series::new(venue, "equity", base, "1d").unwrap(), t[2], None, "test", "").unwrap();
        bad(read(&copy(&d), venue, base), &["1 trading day", "2026-12-03"]);
    }
}

/// A copy made before dividends and splits were copied looks like one without any: it is not read.
#[test]
fn a_copy_without_the_records_of_splits_is_refused() {
    let d = dir("norecords");
    kept(&d, "us", "SPY", &[(10.0, 1.0); 3], &[]);
    let data = copy(&d);
    std::fs::remove_dir_all(data.join("market_snapshot/market/actions")).unwrap();
    bad(read(&data, "us", "SPY"), &["actions"]);
}

#[test]
fn what_is_not_there_is_not_a_failure_and_other_intervals_do_not_fit() {
    let d = dir("absent");
    kept(&d, "us", "SPY", &[(10.0, 1.0); 3], &[]);
    let data = copy(&d);
    assert!(matches!(read(&data, "us", "QQQ"), Err(No::Missing(e)) if e.contains("QQQ")));
    assert!(matches!(load(&data, ("us", "equity", "SPY"), "4h", "", now()), Err(No::NotFor(_))));
    assert!(matches!(load(&data, ("us", "equity", "SPY"), "1d", "1h", now()), Err(No::NotFor(_))));
    assert!(matches!(load(&data, ("binance", "equity", "SPY"), "1d", "", now()), Err(No::NotFor(_))));
}

/// Halted (volume 0): the bar is there with yesterday's price, but nobody could buy. The order waits for the next open; a script that fills there by itself is refused.
#[test]
fn nothing_is_filled_on_a_halted_day() {
    let d = dir("halt");
    kept(&d, "kr", "005930", &[(10.0, 1.0), (10.0, 0.0), (10.0, 0.0), (12.0, 1.0), (13.0, 1.0)], &[]);
    let s = read(&copy(&d), "kr", "005930").unwrap();
    assert_eq!(s.sig.c, [10.0, 10.0, 10.0, 12.0, 13.0]);
    let r = simulate(&s, &Signals { dir: vec![1, 0, 0, 0, 0], ..Default::default() }, &PLAIN, 0.001, 0, 0.0).unwrap();
    assert_eq!((r.trades.len(), r.trades[0].entry), (1, 12.0));
    let own = |a: usize, b: usize| simulate(&s, &Signals { fills: Some(vec![Fill { side: 1, entry: (a, 10.0), exit: Some((b, 12.0)) }]), ..Default::default() }, &PLAIN, 0.001, 0, 0.0);
    for r in [own(1, 3), own(0, 2)] { assert!(r.as_ref().is_err_and(|e| e.contains("halted")), "{r:?}") }
    assert!(own(0, 3).is_ok());
}

/// Korea takes its tax from every sale, whoever the broker is.
#[test]
fn costs_are_those_of_the_country() {
    let (us, kr) = (at_lab::judge::fee("us", "equity"), at_lab::judge::fee("kr", "equity"));
    assert_eq!((us, kr), (0.0005, 0.002));
    assert_eq!([("us", "equity"), ("kr", "equity"), ("binance", "spot")].map(|(v, m)| at_lab::matrix::costs(v, m)), [[0.0006, 0.0012, 0.0020], [0.0036, 0.0042, 0.0050], [0.0006, 0.0012, 0.0020]]);
}

/// The data check knows the stocks that are kept, says how old they are, and does not ask for them when only coins are named.
#[test]
fn the_data_check_covers_the_stocks_that_are_kept() {
    let d = dir("check");
    kept(&d, "us", "SPY", &[(10.0, 1.0); 16], &[]);
    let t = kept(&d, "kr", "005930", &[(10.0, 1.0); 5], &[]);
    let data = copy(&d);
    let look = |v: &[&str], b: &[&str]| { let l = |x: &[&str]| x.iter().map(|x| x.to_string()).collect::<Vec<_>>(); check(&data, [&l(v), &[], &l(b), &[]], 2, now()).unwrap() };
    let l = look(&["us", "kr"], &[]);
    let of = |p: &str| l.iter().find(|i| i.place == p).unwrap_or_else(|| panic!("{p}: {l:?}"));
    assert_eq!((l.len(), of("us/equity 1d").state, of("us/equity 1d").fails()), (2, "ok", false), "{l:?}");
    assert_eq!((of("kr/equity 1d").state, of("kr/equity 1d").fails()), ("stale", true));
    assert!(look(&[], &["BTC"]).iter().all(|i| !i.place.contains("equity")));
    assert_eq!(look(&["us"], &["QQQ"])[0].state, "none");
    let why = at_lab::data::fetch(&data, &l, &|_| panic!("stocks are not fetched here"), std::time::Duration::ZERO, now());
    assert!(why.len() == 1 && why[0].contains("005930") && why[0].contains("quote store"), "{why:?}");
    Store { root: d.join("store") }.writer().unwrap().correct(&Series::new("kr", "equity", "005930", "1d").unwrap(), t[2], None, "test", "").unwrap();
    copy(&d);
    assert_eq!(look(&["kr"], &[])[0].state, "defect");
}
