//! 전략 후보 시험(M104.1) — 설계 docs/2026-12-27-m104-lab-design.md. 측정만 한다: 매매·설정·data/ 를 바꾸지 않는다.
pub mod candidates;
pub mod data;
pub mod engine;
pub mod fetch;
pub mod judge;
pub mod llm;
pub mod ledger;
pub mod matrix;
pub mod sim;
pub mod pine;
pub mod plugins;
pub mod survey;

pub type Res<T> = Result<T, String>;
