//! Writing to the store — only adding, gate, locking, merging, and what follows a death in mid-write or a full disk.
use at_data::store::*;
use at_runtime::store::BarStore;
use std::path::{Path, PathBuf};

const H: i64 = 3_600_000;
const D: i64 = 24 * H;
const NOW: i64 = 4_000_000_000_000;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("at_data_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}
fn ser() -> Series { Series::new("binance", "spot", "BTC", "1h").unwrap() }
fn row(t: i64, close: f64) -> Row { Row { open_time: t, open: close, high: close + 1.0, low: close - 1.0, close, base_vol: 1.0, quote_vol: None, source: "rest".into(), ingested_at: t + H, gate_version: 1, flag: 0 } }
fn rows(ts: &[i64]) -> Vec<Row> { ts.iter().map(|t| row(*t, 100.0)).collect() }
fn times(s: &Store) -> Vec<i64> { s.read(&ser()).unwrap().iter().map(|r| r.open_time).collect() }
fn add(w: &mut Writer, ts: &[i64]) -> Added { w.append(&ser(), rows(ts), 0.01, NOW).unwrap() }
fn day0(root: &Path) -> PathBuf { root.join("binance/spot/BTC/1h/day/1970-01-01.parquet") }
fn manifest(root: &Path) -> serde_json::Value { serde_json::from_slice(&std::fs::read(root.join("binance/spot/BTC/1h/manifest.json")).unwrap()).unwrap() }
#[test]
fn the_engine_and_the_collector_wait_equally_after_a_close() {      // if they differed, the faster would use a bar that is not final or wait for the slower in vain (12-27 decision 25)
    let c = at_runtime::yaml::config(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config.yaml")).unwrap();
    assert_eq!(c["tick_engine"]["bar_close_delay_sec"].as_f64(), Some(at_data::store::GRACE_MS as f64 / 1e3));
}
/// A value the exchange revised (refused as a conflict) does not become the reference for the next bar, and a bar filling a hole is compared with the stored bars on both sides.
#[test]
fn a_jump_is_measured_against_the_stored_neighbours() {
    let mut w = Store { root: dir("neighbor") }.writer().unwrap();
    let mut put = |r: &[(i64, f64)]| { let a = w.append(&ser(), r.iter().map(|x| row(x.0, x.1)).collect(), 0.01, NOW).unwrap(); (a.added, a.conflicts, a.rejected) };
    assert_eq!(put(&[(0, 100.0)]), (1, 0, 0));
    assert_eq!(put(&[(0, 10.0), (H, 10.5)]), (0, 1, 1));             // -89.5 % from the stored 100
    assert_eq!(put(&[(0, 10.0), (H, 100.0)]), (1, 0, 0));            // same as the stored 100
    assert_eq!(put(&[(3 * H, 100.0), (2 * D, 100.0), (2 * D + 2 * H, 20.0 * 100.0)]), (0, 0, 3));
    assert_eq!(put(&[(3 * H, 100.0), (2 * D, 100.0)]), (2, 0, 0));
    assert_eq!(put(&[(2 * H, 500.0)]), (0, 0, 1));                   // a hole in the same day
    assert_eq!(put(&[(2 * H, 185.0 / 2.0 + 90.0)]), (0, 0, 1));      // +82 % from the bar before
    assert_eq!(put(&[(2 * H, 55.0)]), (0, 0, 1));                    // only -45 % from the bar before, but +82 % to the one after
    assert_eq!(put(&[(D, 500.0)]), (0, 0, 1));                       // the neighbours are in the files of other days
    assert_eq!(put(&[(D, 55.0)]), (0, 0, 1));
    assert_eq!(put(&[(2 * H, 101.0), (D, 102.0)]), (2, 0, 0));
    assert_eq!(put(&[(23 * H, 56.0), (2 * D + H, 100.0)]), (0, 0, 2));      // a day already stored (D) lies between the two new bars
    assert!(w.read(&ser()).unwrap().iter().all(|r| r.flag == 0));
}

/// A file that merely cannot be read now is not broken. A truly broken day is fetched again, with the open days after it.
#[cfg(unix)]
#[test]
fn an_unreadable_day_is_kept_and_a_broken_middle_day_is_fetched_again() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("perm");
    let mut w = Store { root: d.clone() }.writer().unwrap();
    add(&mut w, &[22 * H, 23 * H, D, D + H]);
    std::fs::set_permissions(day0(&d), std::fs::Permissions::from_mode(0o000)).unwrap();
    let r = w.recover(&ser());
    std::fs::set_permissions(day0(&d), std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(r.is_err() && times(&w) == [22 * H, 23 * H, D, D + H], "{r:?}");
    std::fs::write(day0(&d), b"PAR1").unwrap();
    assert_eq!((w.recover(&ser()), w.last(&ser()).unwrap()), (Ok(2), None));      // if only the later day stayed, the earlier one would never come again
    add(&mut w, &[22 * H, 23 * H, D, D + H]);
    assert_eq!((times(&w), w.recover(&ser())), (vec![22 * H, 23 * H, D, D + H], Ok(0)));
}

/// Makes the manifest unwritable = leaves the same state as a death right after writing the bar file.
fn no_manifest<T>(root: &Path, f: impl FnOnce() -> T) -> T {
    let b = root.join("binance/spot/BTC/1h/manifest.json.tmp");
    std::fs::create_dir_all(&b).unwrap();
    let r = f();
    std::fs::remove_dir(&b).unwrap();
    r
}

#[test]
fn stored_bars_are_never_overwritten() {
    let d = dir("add");
    let mut w = Store { root: d.clone() }.writer().unwrap();
    assert_eq!(add(&mut w, &[H, 0]), Added { added: 2, ..Default::default() });
    assert_eq!(add(&mut w, &[H, 2 * H]), Added { added: 1, same: 1, ..Default::default() });
    let mut near = row(0, 100.01);                                   // within 1 tick and 0.1 % of volume = the same bar
    (near.high, near.low, near.base_vol) = (101.0, 99.0, 1.001);
    assert_eq!(w.append(&ser(), vec![near], 0.01, NOW).unwrap().same, 1);
    let mut vol = row(0, 100.0);
    vol.base_vol = 10.0;                                             // a volume in other units, such as OKX contracts, is a different bar
    for x in [row(0, 100.02), vol] { assert_eq!(w.append(&ser(), vec![x], 0.01, NOW).unwrap(), Added { conflicts: 1, ..Default::default() }) }
    assert_eq!(w.read(&ser()).unwrap()[0], row(0, 100.0));
    let c = w.lines("conflicts.jsonl").unwrap();
    assert_eq!((c.len(), c[1]["stored"][4].as_f64(), c[1]["incoming"][4].as_f64()), (2, Some(1.0), Some(10.0)));
    assert!(w.append(&ser(), rows(&[5 * H, 5 * H]), 0.01, NOW).is_err());
    assert_eq!(w.last(&ser()).unwrap().unwrap().open_time, 2 * H);
}

/// The hourly re-check does not pile up the same conflict again — not even after a restart. If the value changes again it is written anew.
#[test]
fn the_same_conflict_is_written_and_counted_once() {
    let d = dir("once");
    let ask = |w: &mut Writer, x: Row| w.append(&ser(), vec![x], 0.01, NOW).unwrap().conflicts;
    let mut w = Store { root: d.clone() }.writer().unwrap();
    add(&mut w, &[0, H]);
    assert_eq!((ask(&mut w, row(0, 105.0)), ask(&mut w, row(0, 105.0))), (1, 0));
    drop(w);
    let mut w = Store { root: d.clone() }.writer().unwrap();
    assert_eq!(ask(&mut w, row(0, 105.0)), 0);
    assert_eq!((ask(&mut w, row(0, 106.0)), ask(&mut w, row(H, 105.0)), ask(&mut w, row(0, 105.0))), (1, 1, 0));      // another value · another bar · back to the first value
    let other = Series::new("okx", "spot", "BTC", "1h").unwrap();
    w.append(&other, rows(&[0]), 0.01, NOW).unwrap();
    assert_eq!(w.append(&other, vec![row(0, 105.0)], 0.01, NOW).unwrap().conflicts, 1);                               // another series
    assert_eq!(w.lines("conflicts.jsonl").unwrap().len(), 4);
    assert_eq!(w.read(&ser()).unwrap(), rows(&[0, H]));                                                               // the stored value stays
}

#[test]
fn past_days_lock_and_past_months_become_one_file() {
    let d = dir("lock");
    let mut w = Store { root: d.clone() }.writer().unwrap();
    add(&mut w, &[0, H, 30 * D, 31 * D - H]);
    let before = w.read(&ser()).unwrap();
    assert_eq!(w.settle(&ser(), 31 * D).unwrap(), 1);                // the last bar completed January
    let m = manifest(&d);
    assert_eq!(m["files"].as_object().unwrap().keys().collect::<Vec<_>>(), ["month/1970-01.parquet"]);
    assert_eq!((m["files"]["month/1970-01.parquet"]["rows"].as_i64(), m["retired"].as_object().unwrap().len()), (Some(4), 2));
    assert_eq!(w.read(&ser()).unwrap(), before);
    assert_eq!(add(&mut w, &[5 * H]), Added { locked: 1, ..Default::default() });      // a merged month
    assert_eq!(add(&mut w, &[31 * D]).added, 1);
    assert_eq!((w.gc(&ser(), 38 * D - 1).unwrap(), w.gc(&ser(), 38 * D).unwrap()), (0, 2));
    assert!(!day0(&d).exists());
    assert_eq!(times(&w), [0, H, 30 * D, 31 * D - H, 31 * D]);
}

/// Locked by date alone, a delay or restart across midnight would keep the rest of that day's bars out for good.
#[test]
fn a_day_stays_open_until_its_last_bar_is_stored() {
    let d = dir("open");
    let mut w = Store { root: d.clone() }.writer().unwrap();
    add(&mut w, &[21 * H, 22 * H]);
    w.settle(&ser(), D + H).unwrap();                                // 01 h of the next day, the 23 h bar has not come yet
    assert_eq!(add(&mut w, &[23 * H]).added, 1);
    w.settle(&ser(), D + H).unwrap();
    assert_eq!(add(&mut w, &[20 * H]).locked, 1);
    assert!(w.compact_month(&ser(), "1970-01", 0).is_ok());
    add(&mut w, &[32 * D]);
    assert!(w.compact_month(&ser(), "1970-02", 0).unwrap_err().contains("not locked"));
}

#[test]
fn the_gate_stores_only_closed_well_formed_bars() {
    let d = dir("gate");
    let mut w = Store { root: d.clone() }.writer().unwrap();
    add(&mut w, &[0]);
    let bad = |f: fn(&mut Row)| { let mut r = row(H, 100.0); f(&mut r); r };
    for (r, why) in [
        (bad(|r| r.close = f64::NAN), "empty value"), (bad(|r| r.base_vol = f64::NAN), "empty value"), (bad(|r| r.low = 0.0), "0 or less"), (bad(|r| r.high = 99.5), "out of line"), (bad(|r| r.low = 100.5), "out of line"),
        (bad(|r| r.base_vol = -1.0), "negative"), (bad(|r| r.open_time += 1), "start of a bar"), (row(H, 181.0), "sudden jump"), (row(H, 19.0), "sudden jump"),
    ] {
        let a = w.append(&ser(), vec![r, row(2 * H, 100.0)], 0.01, NOW).unwrap();
        assert!(a.rejected == 2 && a.added == 0 && a.why.contains(why), "{a:?}");
    }
    let a = w.append(&ser(), rows(&[H]), 0.01, 2 * H + 2_999).unwrap();                         // before close + 3 s
    assert!(a.why.contains("not closed yet"), "{a:?}");
    assert_eq!(w.append(&ser(), rows(&[H]), 0.01, 2 * H + 8_000).unwrap().added, 1);
    let mut z = row(2 * H, 100.0);
    z.base_vol = 0.0;                                                                           // a bar without trades is a real bar
    assert_eq!(w.append(&ser(), vec![z, row(3 * H, 131.0)], 0.01, NOW).unwrap().added, 2);
    assert_eq!(w.read(&ser()).unwrap().iter().map(|r| r.flag).collect::<Vec<_>>(), [0, 0, 0, 1]);      // over 30 % gets a warning mark
    assert_eq!(w.append(&ser(), vec![row(H, f64::NAN)], 0.01, NOW).unwrap().conflicts, 1);      // a bar that is already there is compared, not gated
}

#[test]
fn a_real_jump_is_stored_only_after_a_person_approves_that_bar() {
    let d = dir("jump");
    let mut w = Store { root: d.clone() }.writer().unwrap();
    add(&mut w, &[0]);
    let two = || vec![row(H, 200.0), row(2 * H, 20.0)];
    assert_eq!(w.append(&ser(), two(), 0.01, NOW).unwrap().rejected, 2);
    std::fs::write(d.join("approved_outliers.jsonl"), "{\"series\": \"binance/sp").unwrap();       // a line cut off in mid-write
    assert!(w.approve(&ser(), H + 1, "x").is_err() && w.approve(&ser(), i64::MAX / H * H, "x").is_err());
    w.approve(&ser(), H, "checked against the exchange's original").unwrap();
    assert_eq!(w.append(&ser(), two(), 0.01, NOW).unwrap().rejected, 2);                           // with an unapproved bar among them all stay quarantined
    assert_eq!(w.append(&ser(), vec![row(H, 200.0)], 0.01, NOW).unwrap().added, 1);
    assert_eq!(w.last(&ser()).unwrap().unwrap().flag, 1);
}

#[test]
fn a_file_written_just_before_death_is_not_counted_twice() {
    let d = dir("orphan");
    let mut w = Store { root: d.clone() }.writer().unwrap();
    std::fs::create_dir_all(day0(&d).parent().unwrap()).unwrap();
    assert!(no_manifest(&d, || w.append(&ser(), rows(&[0, H]), 0.01, NOW)).is_err());
    assert!(day0(&d).exists() && times(&w).is_empty());
    assert_eq!(add(&mut w, &[0, H, 2 * H]).added, 3);
    assert_eq!(times(&w), [0, H, 2 * H]);
}

#[test]
fn a_day_file_newer_than_the_manifest_is_adopted() {
    for boot in [true, false] {
        let d = dir(&format!("adopt{boot}"));
        let mut w = Store { root: d.clone() }.writer().unwrap();
        add(&mut w, &[0]);
        assert!(no_manifest(&d, || w.append(&ser(), rows(&[H]), 0.01, NOW)).is_err());
        assert_eq!(manifest(&d)["files"]["day/1970-01-01.parquet"]["rows"], 1);
        if boot { assert_eq!((w.recover(&ser()).unwrap(), w.recover(&ser()).unwrap()), (1, 0)) }
        assert_eq!(w.lock_days(&ser(), &["1970-01-01".into()]).unwrap(), 1);
        let f = manifest(&d)["files"]["day/1970-01-01.parquet"].clone();
        assert!(f["rows"] == 2 && f["locked"] == true && f["sha256"] == at_data::sha::sha256(&std::fs::read(day0(&d)).unwrap()).as_str(), "{f}");
        assert_eq!(w.lines("repairs.jsonl").unwrap().len(), 1);
        assert_eq!(w.compact_month(&ser(), "1970-01", 0).unwrap(), 2);
    }
}

/// The other way round: the manifest is there but a bar file is missing or broken — only that day is fetched again and the rest reads as before.
#[test]
fn a_lost_or_broken_open_day_is_fetched_again() {
    let other_day = |d: &Path| {
        let mut x = Store { root: d.join("x") }.writer().unwrap();
        x.append(&ser(), rows(&[2 * D]), 0.01, NOW).unwrap();
        std::fs::read(d.join("x/binance/spot/BTC/1h/day/1970-01-03.parquet")).unwrap()
    };
    for how in ["none", "broken", "another day"] {
        let d = dir("lost");
        let mut w = Store { root: d.clone() }.writer().unwrap();
        add(&mut w, &[23 * H, D, D + H]);
        w.lock_days(&ser(), &["1970-01-01".into()]).unwrap();
        let p = day0(&d).with_file_name("1970-01-02.parquet");
        match how { "none" => std::fs::remove_file(&p).unwrap(), "broken" => std::fs::write(&p, b"PAR1").unwrap(), _ => std::fs::write(&p, other_day(&d)).unwrap() }
        if how != "another day" { assert!(w.read(&ser()).is_err()) }
        assert!(w.lock_days(&ser(), &["1970-01-02".into()]).is_err());
        assert_eq!(w.recover(&ser()).unwrap(), 1);
        assert_eq!(w.last(&ser()).unwrap().unwrap().open_time, 23 * H, "{how}");
        assert_eq!(add(&mut w, &[D, D + H]).added, 2);
        assert_eq!(times(&w), [23 * H, D, D + H]);
    }
}

/// Disk full = a new file cannot be written to the end. The old file and the manifest stay, and writing goes on once there is room.
#[test]
fn a_failed_write_keeps_the_old_file() {
    let d = dir("full");
    let mut w = Store { root: d.clone() }.writer().unwrap();
    add(&mut w, &[0]);
    let (old, man) = (std::fs::read(day0(&d)).unwrap(), manifest(&d));
    let tmp = day0(&d).with_file_name("1970-01-01.parquet.tmp");
    std::fs::create_dir(&tmp).unwrap();
    assert!(w.append(&ser(), rows(&[H]), 0.01, NOW).is_err());
    assert!(std::fs::read(day0(&d)).unwrap() == old && manifest(&d) == man);
    std::fs::remove_dir(&tmp).unwrap();
    assert_eq!(add(&mut w, &[H]).added, 1);
    assert!(!tmp.exists());
}

#[test]
fn corrections_apply_on_read_and_survive_a_torn_line() {
    let d = dir("corr");
    let mut w = Store { root: d.clone() }.writer().unwrap();
    add(&mut w, &[0, H, 2 * H]);
    let one = |k: &str, v: f64| serde_json::json!({ k: v }).as_object().cloned();
    std::fs::write(d.join("corrections.jsonl"), "{\"series\": \"okx/spot/ETH/1h\", \"open_ti").unwrap();      // a line cut off while writing another series' correction
    w.correct(&ser(), H, one("close", 99.0), "correction by the exchange", "x").unwrap();
    w.correct(&ser(), 2 * H, None, "fake bar during maintenance", "y").unwrap();
    let r = w.read(&ser()).unwrap();
    assert_eq!((r.len(), r[1].close, r[1].open, r[1].flag, r[0].flag), (2, 99.0, 100.0, CORRECTED, 0));
    assert_eq!(read_file(&day0(&d)).unwrap().len(), 3);                                             // what is stored stays
    assert!(w.correct(&ser(), 0, None, "", "z").is_err());
    w.correct(&ser(), 7 * H, one("close", 99.0), "a bar that was not there", "z").unwrap();
    assert!(w.read(&ser()).unwrap_err().contains("no open"));                                      // it does not make up a value it does not know
    std::fs::remove_file(d.join("corrections.jsonl")).unwrap();
    std::fs::create_dir(d.join("corrections.jsonl")).unwrap();
    assert!(w.read(&ser()).is_err());                                // a file that cannot be read does not mean there are no corrections
    // Written after a cut-off line of another record, the new line is still whole
    std::fs::write(d.join("repairs.jsonl"), "{\"a\": 1}\n{\"b\"").unwrap();
    assert!(no_manifest(&d, || w.append(&ser(), rows(&[3 * H]), 0.01, NOW)).is_err());
    w.recover(&ser()).unwrap();
    let t = std::fs::read_to_string(d.join("repairs.jsonl")).unwrap();
    assert!(t.lines().count() == 3 && serde_json::from_str::<serde_json::Value>(t.lines().last().unwrap()).is_ok(), "{t}");
}

#[test]
#[ignore = "the process the test below starts on its own"]
fn hold_lock() {
    let _w = Store { root: std::env::var("AT_ROOT").unwrap().into() }.writer().unwrap();
    println!("\nheld");
    std::thread::sleep(std::time::Duration::from_secs(60));
}

/// One writing process. A .writer.lock file left by a dead process does not block.
#[test]
fn one_writer_and_a_dead_writer_leaves_no_lock() {
    use std::io::BufRead;
    let d = dir("one");
    let s = Store { root: d.clone() };
    let mut c = std::process::Command::new(std::env::current_exe().unwrap()).args(["--ignored", "--exact", "hold_lock", "--nocapture"]).env("AT_ROOT", &d).stdout(std::process::Stdio::piped()).spawn().unwrap();
    let held = std::io::BufReader::new(c.stdout.take().unwrap()).lines().any(|l| l.unwrap().contains("held"));
    let busy = s.writer().err();
    c.kill().unwrap();
    c.wait().unwrap();
    assert!(held && busy.unwrap().contains("is writing"));
    assert!(d.join(".writer.lock").exists());
    let w = s.writer().unwrap();
    assert!(s.writer().is_err());
    drop(w);
    assert!(s.writer().is_ok());
}

/// The way the trading bot reads (at-runtime) and the same columns and compression pandas used.
#[test]
fn files_look_like_the_ones_the_bot_already_reads() {
    use parquet::file::reader::{FileReader, SerializedFileReader};
    let d = dir("shape");
    let mut w = Store { root: d.clone() }.writer().unwrap();
    let mut q = row(H, 100.5);
    q.quote_vol = Some(3.0);
    w.append(&ser(), vec![row(0, 100.0), q.clone()], 0.01, NOW).unwrap();
    assert_eq!(w.read(&ser()).unwrap(), [row(0, 100.0), q]);                                       // no quote volume is none, not 0
    let f = SerializedFileReader::new(std::fs::File::open(day0(&d)).unwrap()).unwrap();
    let mut cols = vec![];
    for c in f.metadata().row_group(0).columns() { cols.push(format!("{} {:?} {:?} {:?}", c.column_descr().name(), c.column_type(), c.compression(), c.column_descr().self_type().get_basic_info().repetition())) }
    let want = ["open_time INT64", "open DOUBLE", "high DOUBLE", "low DOUBLE", "close DOUBLE", "base_vol DOUBLE", "quote_vol DOUBLE", "source BYTE_ARRAY", "ingested_at INT64", "gate_version INT32", "flag INT32"].map(|x| format!("{x} SNAPPY OPTIONAL"));
    assert_eq!(cols, want);
    // A bar with missing values is not read as 0
    use arrow_array::*;
    let (i, x, n): (ArrayRef, ArrayRef, ArrayRef) = (std::sync::Arc::new(Int64Array::from(vec![0])), std::sync::Arc::new(Float64Array::from(vec![1.0])), std::sync::Arc::new(Float64Array::from(vec![None::<f64>])));
    let (s, g, u): (ArrayRef, ArrayRef, ArrayRef) = (std::sync::Arc::new(StringArray::from(vec!["rest"])), std::sync::Arc::new(UInt16Array::from(vec![1])), std::sync::Arc::new(UInt32Array::from(vec![0])));
    for (vol, ok) in [(&x, true), (&n, false)] {
        let b = RecordBatch::try_from_iter_with_nullable([("open_time", &i), ("open", &x), ("high", &x), ("low", &x), ("close", &x), ("base_vol", vol), ("quote_vol", &n), ("source", &s), ("ingested_at", &i), ("gate_version", &g), ("flag", &u)].map(|(k, a)| (k, a.clone(), true))).unwrap();
        let p = d.join("null.parquet");
        let mut w = parquet::arrow::ArrowWriter::try_new(std::fs::File::create(&p).unwrap(), b.schema(), None).unwrap();
        w.write(&b).unwrap();
        w.close().unwrap();
        assert_eq!(read_file(&p).is_ok(), ok);
    }
    let b = BarStore::open(&d, "binance", "spot", "BTC", "1h").unwrap().after(-1, NOW);
    assert_eq!(b.iter().map(|b| (b.t_ms, b.close, b.volume)).collect::<Vec<_>>(), [(0, 100.0, 1.0), (H, 100.5, 1.0)]);
}

#[test]
fn series_names_cannot_leave_the_store() {
    for (v, m, b, t) in [("..", "spot", "BTC", "1h"), ("binance", "spot", "../x", "1h"), ("binance", "spot", "", "1h"), ("binance", "spot", "BTC", "0h"), ("binance", "spot", "BTC", "1w"), ("us", "equity", "XLK", "1h"), ("kr", "equity", "005930", "1h"), ("jp", "equity", "7203", "1d")] {
        assert!(Series::new(v, m, b, t).is_err(), "{v} {m} {b} {t}");
    }
    assert!(Series::new("us", "equity", "BRK-B", "1d").is_ok());
}

/// For a one-time comparison (normally not run): AT_SRC = a copy of the operating store, AT_DST = folder to write to, AT_SERIES = series joined by commas. The two stores are also compared the way the trading bot reads them.
#[test]
#[ignore = "needs the copy of the operating store"]
fn rewrite_a_copy_of_the_live_store() {
    let env = |k: &str| std::env::var(k).unwrap();
    let (src, dst) = (Store { root: env("AT_SRC").into() }, Store { root: env("AT_DST").into() });
    let mut w = dst.writer().unwrap();
    for key in env("AT_SERIES").split(',') {
        let k: Vec<&str> = key.split('/').collect();
        let s = Series::new(k[0], k[1], k[2], k[3]).unwrap();
        let (rows, had) = (src.read(&s).unwrap(), dst.read(&s).map_or(0, |r| r.len()));
        w.add_actions(&s, &src.actions(&s).unwrap(), 0).unwrap();      // read back in the shares of their day: written as before every split, so nothing is divided out twice
        w.recover(&s).unwrap();
        let a = w.append(&s, rows.clone(), 0.0, NOW).unwrap();
        w.settle(&s, NOW).unwrap();
        let got = dst.read(&s).unwrap();
        let bare = |v: &[Row]| v.iter().map(|r| Row { flag: 0, ..r.clone() }).collect::<Vec<_>>();
        let bars = |r: &Path| BarStore::open(r, k[0], k[1], k[2], k[3]).unwrap().after(-1, NOW);
        let flags = rows.iter().zip(&got).filter(|(a, b)| a.flag != b.flag).count();
        println!("{key}: bars {} · there before {had} · newly written {} · conflicts {} · rejected {} · saved values {} · read by the bot {} · bars with another flag {flags}", rows.len(), a.added, a.conflicts, a.rejected, if bare(&rows) == bare(&got) { "same" } else { "differs" }, if bars(&src.root) == bars(&dst.root) { "same" } else { "differs" });
    }
}

/// A disk that is really full (normally not run): AT_SMALL = a volume of a few MB. When a write fails, every bar stored so far still reads, and writing goes on once there is room.
#[test]
#[ignore = "needs a small volume"]
fn a_really_full_disk() {
    let d = PathBuf::from(std::env::var("AT_SMALL").unwrap());
    let mut w = Store { root: d.join("market") }.writer().unwrap();
    let fill = d.join("fill");
    let day = |k: i64| -> Vec<Row> { (0..24).map(|h| row(k * D + h * H, 100.0 + (k * 24 + h) as f64 * 1e-7)).collect() };
    w.append(&ser(), day(0), 0.0, NOW).unwrap();
    let mut size = 1 << 20;                                          // fills what is left, down to 4 KB
    let mut f = std::fs::File::create(&fill).unwrap();
    while size >= 4096 { if std::io::Write::write_all(&mut f, &vec![1u8; size]).is_err() || f.sync_all().is_err() { size /= 2 } }
    let mut k = 1;
    let err = loop { match w.append(&ser(), day(k), 0.0, NOW) { Ok(a) => { assert_eq!(a.added, 24); k += 1 } Err(e) => break e } };
    println!("failed after saving {k} days: {err}");
    let log = w.correct(&ser(), 0, None, &"reason".repeat(100_000), "x");
    println!("writing a long line: {log:?}, lines left {:?}", w.lines("corrections.jsonl").map(|l| l.len()));
    if log.is_err() { assert_eq!(w.read(&ser()).unwrap().len() as i64, k * 24) }
    drop(f);
    std::fs::remove_file(&fill).unwrap();
    w.recover(&ser()).unwrap();
    assert_eq!(w.append(&ser(), day(k), 0.0, NOW).unwrap().added + w.append(&ser(), day(k), 0.0, NOW).unwrap().same, 48);
    assert_eq!(w.read(&ser()).unwrap().len() as i64, (k + 1) * 24);
}
