//! The store is free again the moment its writer is gone.
#[path = "../../testkit/temp.rs"]
mod temp;
use at_data::store::Store;
use std::sync::atomic::{AtomicBool, Ordering};

/// A program started at that very moment by another thread has a copy of every open file until it runs. It must not keep the lock (2027-01-02: "another process is writing to the store", one test in hundreds).
#[test]
fn a_program_started_meanwhile_does_not_keep_the_lock() {
    let (s, stop) = (Store { root: temp::dir("store_lock") }, AtomicBool::new(false));
    std::thread::scope(|t| {
        for _ in 0..4 { t.spawn(|| while !stop.load(Ordering::Relaxed) { assert!(std::process::Command::new("true").status().unwrap().success()) }); }
        let refused = (0..2000).filter(|_| s.writer().is_err()).count();
        stop.store(true, Ordering::Relaxed);
        assert_eq!(refused, 0);
    });
    let _w = s.writer().unwrap();
    assert!(s.writer().is_err(), "two at once are still refused");
}
