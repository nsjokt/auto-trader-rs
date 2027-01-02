//! Cost of the paper fills: signs for both sides, the minute that is asked for, and nothing silently left out.
use at_data::venue::Place;
use at_ops::fills::{cost, place, table};
use serde_json::{json, Value};

fn trade(side: &str, a: f64, b: f64, pnl: f64) -> Value { json!({"side": side, "entry_price": a, "exit_price": b, "size_usd": 100.0, "pnl_usd": pnl, "opened_at": "2027-01-01T00:00:32Z", "closed_at": "2027-01-01T02:05:59Z", "reason": "stop"}) }
const T: i64 = 1_798_761_600_000;      // 2027-01-01 00:00 UTC

#[test]
fn a_worse_price_is_a_cost_on_either_side() {
    let mut asked = vec![];
    let mut open = |t: i64| { asked.push(t); Ok(if t == T { 100.0 } else { 110.0 }) };
    // bought 1% above the market, sold 1% below it; the price moved 108.9/101 and 0.1% went for fees
    let c = cost("e", &trade("long", 101.0, 108.9, (108.9 / 101.0 - 1.0) * 100.0 - 0.1), &mut open).unwrap();
    assert!((c.entry - 1.0).abs() < 1e-9 && (c.exit - 1.0).abs() < 1e-9 && (c.fees - 0.1).abs() < 1e-9, "{} {} {}", c.entry, c.exit, c.fees);
    // sold short 1% below the market, bought back 1% above it
    let c = cost("e", &trade("short", 99.0, 111.1, -(111.1 / 99.0 - 1.0) * 100.0 - 0.1), &mut open).unwrap();
    assert!((c.entry - 1.0).abs() < 1e-9 && (c.exit - 1.0).abs() < 1e-9 && (c.fees - 0.1).abs() < 1e-9, "{} {} {}", c.entry, c.exit, c.fees);
    assert_eq!(asked, [T, T + 125 * 60_000, T, T + 125 * 60_000]);      // the minutes of the fills, from their start
}

#[test]
fn what_is_missing_is_an_error() {
    let mut open = |_| Ok(100.0);
    for (k, v) in [("side", json!(null)), ("side", json!("flat")), ("entry_price", json!(null)), ("exit_price", json!(0.0)), ("size_usd", json!(0.0)), ("pnl_usd", json!(null)), ("closed_at", json!(null)), ("opened_at", json!("yesterday"))] {
        let mut t = trade("long", 100.0, 100.0, 0.0);
        t[k] = v.clone();
        assert!(cost("e", &t, &mut open).is_err(), "{k} = {v}");
    }
    assert!(cost("e", &trade("long", 100.0, 100.0, 0.0), &mut |_| Err("no bar".into())).is_err());
}

#[test]
fn the_market_comes_from_the_spec() {
    let one = json!({"insts": {"btc": {"id": "BINANCE:BTCUSDT.SPOT"}, "chart": {"id": "OKX:ETHUSDT.PERP"}}});
    assert_eq!(place(&one, "ETH"), Some((Place::OkxPerp, "ETH")));
    assert_eq!(place(&one, "SOL"), None);      // not the coin of this engine: never another coin's price
    assert_eq!(place(&json!({"insts": {"SOL": {"id": "BINANCE:SOLUSDT.SPOT"}}}), "SOL"), Some((Place::BnSpot, "SOL")));
    assert_eq!((place(&json!({"insts": {}}), "SPY"), place(&json!({}), "XRP")), (None, None));
}

#[test]
fn the_table_has_every_engine_every_reason_and_all() {
    let c = |engine: &str, entry: f64, reason: &str| at_ops::fills::Cost { engine: engine.into(), reason: reason.into(), entry, exit: 0.0, fees: 0.1 };
    let t = table(&[c("a", 0.1, "stop"), c("a", 0.3, "signal"), c("b", 0.8, "stop")]);
    assert_eq!(t.len(), 5, "{t:#?}");
    assert!(t[0].starts_with("a ") && t[0].contains("+0.200 +0.200 +0.300") && t[0].ends_with("+0.300 +0.300 +0.400"), "{}", t[0]);      // an even number: the middle of the two
    assert!(t[3].starts_with("exit by stop") && t[4].starts_with("all") && t[4].contains("   3   ") && t[4].contains("+0.300 +0.400 +0.800"), "{t:#?}");
}
