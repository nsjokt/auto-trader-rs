//! The screen server (M102.4): address table, gate, static files, reading addresses, and the calculations the screens show (calc).
pub mod calc;
/// Private part (M107.2) — present in the operating repository only; build.rs sets `cfg(private)` when the folder is there.
#[cfg(private)]
mod private;
pub mod ctx;
pub mod guard;
pub mod ledger;
pub mod read_bars;
pub mod read_board;
pub mod read_chart;
pub mod read_ledger;
pub mod read_ops;
pub mod route;
pub mod stat;
pub mod strategy;
pub mod write;
