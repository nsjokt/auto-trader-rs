//! Testing strategy candidates (M104.1) — design docs/2026-12-27-m104-lab-design.md. It only measures: trading, config and data/ are not changed.
pub mod calibrate;
pub mod candidates;
pub mod checks;
pub mod data;
pub mod engine;
pub mod fetch;
pub mod idea;
pub mod judge;
pub mod llm;
pub mod ledger;
pub mod matrix;
pub mod overfit;
pub mod sim;
pub mod pine;
pub mod plugins;
pub mod survey;
pub mod trials;
pub mod wide;

pub type Res<T> = Result<T, String>;
