//! The scheduled jobs and their runner (M102.4 step 2). Timetable = sched.rs.
pub mod alerts;
pub mod backup;
pub mod book;
pub mod brief;
pub mod cleanup;
pub mod collect;
pub mod daily;
pub mod discord;
pub mod judge;
pub mod ledger;
pub mod liq;
pub mod pricealert;
#[cfg(private)]
mod private;
#[cfg(private)]
pub use private::listing;
pub mod parity;
pub mod replay_data;
pub mod report;
pub mod sched;
pub mod tiers;
pub mod web;

pub type Res<T> = Result<T, String>;

/// Replaces a file whole — a reader never sees half of it, and a death in mid-write leaves the old one.
pub fn replace(p: &std::path::Path, text: &str) -> Res<()> {
    use std::io::Write;
    let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
    let r = std::fs::File::create(&tmp).and_then(|mut f| f.write_all(text.as_bytes()).and_then(|_| f.sync_all())).and_then(|_| std::fs::rename(&tmp, p));
    if r.is_err() { std::fs::remove_file(&tmp).ok(); }      // even if this fails too, the thing to report is the write error
    r.map_err(|e| format!("{}: {e}", p.display()))
}
