//! M89 P1 at-core — 운영 엔진이 함께 쓰는 순수 계산. 판단은 Python 정본과 함수 단위 골든으로 같음을 증명한다.
pub mod guard;
/// Private part (M107.2) — present in the operating repository only; build.rs sets `cfg(private)` when the folder is there.
#[cfg(private)]
mod private;
#[cfg(private)]
pub use private::*;      // its modules keep their old paths (at_core::<module>)
pub mod fill;
pub mod perf;
