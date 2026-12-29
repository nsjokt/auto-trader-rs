//! 거래 골든: Rust directional(BTC·ETH) 리플레이(1분 감시) = Python 운영 엔진 리플레이.
mod common;

#[test]
fn directional_replay_matches_python_trade_golden() { common::replay_equals_golden("directional") }
