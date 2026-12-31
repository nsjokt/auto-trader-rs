//! M89 P1 at-core — the pure calculations the operating engines share. Function-level goldens prove that the decisions equal the Python originals.
pub mod guard;
/// Private part (M107.2) — present in the operating repository only; build.rs sets `cfg(private)` when the folder is there.
#[cfg(private)]
mod private;
#[cfg(private)]
pub use private::*;      // its modules keep their old paths (at_core::<module>)
pub mod fill;
pub mod perf;
