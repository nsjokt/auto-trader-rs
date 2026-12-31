//! The copy outside the volume.
use at_data::snapshot::{export, Copied};
use at_data::store::*;
use at_runtime::store::BarStore;

const H: i64 = 3_600_000;
const D: i64 = 24 * H;

#[test]
fn only_locked_and_intact_files_are_copied_and_old_lists_are_dropped() {
    let d = std::env::temp_dir().join(format!("at_data_snap_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let (root, dest) = (d.join("a"), d.join("b"));
    let s = Series::new("okx", "perp", "ETH", "2h").unwrap();
    let mut w = Store { root: root.clone() }.writer().unwrap();
    let rows = [0, D, 2 * D].map(|t| Row { open_time: t, open: 2.0, high: 2.0, low: 2.0, close: 2.0, base_vol: 1.0, quote_vol: None, source: "rest".into(), ingested_at: t, gate_version: 1, flag: 0 });
    w.append(&s, rows.to_vec(), 0.01, 9 * D).unwrap();
    w.lock_days(&s, &["1970-01-01".into(), "1970-01-02".into()]).unwrap();
    w.append(&s, vec![Row { close: 1.9, low: 1.9, ..rows[0].clone() }], 0.01, 9 * D).unwrap();      // the conflict record is copied too
    assert_eq!(export(&root, &dest, 20 * D, false).unwrap(), Copied { series: 1, copied: 2, ..Default::default() });
    let open = |r: &std::path::Path| BarStore::open(r, "okx", "perp", "ETH", "2h").unwrap().after(-1, 9 * D).iter().map(|b| b.t_ms).collect::<Vec<_>>();
    assert_eq!(open(&dest.join("market")), [0, D]);                                                 // an open day still changes
    assert!(dest.join("market/conflicts.jsonl").exists() && dest.join("manifests/19700121/conflicts.jsonl").exists());
    let day = |r: &std::path::Path, n: u32| r.join(format!("okx/perp/ETH/2h/day/1970-01-0{n}.parquet"));
    std::fs::write(day(&dest.join("market"), 1), b"x").unwrap();
    assert_eq!(export(&root, &dest, 21 * D, false).unwrap(), Copied { series: 1, present: 2, ..Default::default() });
    let full = export(&root, &dest, 21 * D, true).unwrap();                                         // the weekly full check finds the damaged copy and takes it off the list
    assert_eq!((full.verified, full.mismatch.len(), open(&dest.join("market"))), (2, 1, vec![D]));
    w.lock_days(&s, &["1970-01-03".into()]).unwrap();
    std::fs::write(day(&root, 3), b"x").unwrap();                                                   // an original that differs from the list is not copied
    let r = export(&root, &dest, 35 * D, false).unwrap();
    assert!(r.copied == 1 && r.mismatch.len() == 1 && !day(&dest.join("market"), 3).exists(), "{r:?}");
    assert_eq!(open(&dest.join("market")), [0, D]);                                                 // the damaged copy of the first day was made anew
    let mut left: Vec<_> = std::fs::read_dir(dest.join("manifests")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    assert_eq!(left, ["19700122", "19700205"]);                                                     // 19700121, over 14 days old, is deleted
}

/// With the store folder not mounted there is nothing to copy — that is not 'all copied'.
#[test]
fn an_empty_store_is_not_a_finished_backup() {
    let d = std::env::temp_dir().join(format!("at_data_snap_none_{}", std::process::id()));
    std::fs::create_dir_all(d.join("a")).unwrap();
    let r = export(&d.join("a"), &d.join("b"), 20 * D, false);
    assert!(r.as_ref().is_err_and(|e| e.contains("no series to copy")), "{r:?}");
    std::fs::remove_dir_all(d).unwrap();
}
