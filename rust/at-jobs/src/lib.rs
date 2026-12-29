//! 예약 작업과 그 실행기(M102.4 단계 2). 시각표 = sched.rs.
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

/// 파일을 통째로 바꾼다 — 읽는 쪽이 반쪽을 보지 않고, 쓰다 죽어도 옛것이 남는다.
pub fn replace(p: &std::path::Path, text: &str) -> Res<()> {
    use std::io::Write;
    let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
    let r = std::fs::File::create(&tmp).and_then(|mut f| f.write_all(text.as_bytes()).and_then(|_| f.sync_all())).and_then(|_| std::fs::rename(&tmp, p));
    if r.is_err() { std::fs::remove_file(&tmp).ok(); }      // 치우기까지 안 되어도 알릴 것은 쓰기 오류다
    r.map_err(|e| format!("{}: {e}", p.display()))
}
