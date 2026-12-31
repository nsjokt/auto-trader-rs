//! Trade golden: the Rust directional replay (BTC, ETH, watching 1-minute bars) = the replay of the Python operating engine.
mod common;

#[test]
fn directional_replay_matches_python_trade_golden() { common::replay_equals_golden("directional") }
