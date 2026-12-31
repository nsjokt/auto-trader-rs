//! Converted Pine script → trades of a candidate (at_lab::pine), and the texts at-lab import writes.
#[path = "../../at-pine/tests/gen/orders.rs"]
mod orders;
#[path = "../../at-pine/tests/gen/lang6.rs"]
mod lang6;
#[path = "../../at-pine/tests/gen/higher.rs"]
mod higher;
use at_lab::data::Bars;
use at_lab::judge::looks_ahead;
use at_lab::pine::import::{name, registered, texts, Ask};
use at_lab::pine::{columns, fills, positions};
use at_lab::sim::{Fill, Signals};
use at_pine::broker::{Broker, Conf, Fee, Size};
use at_pine::Bar;
use std::path::Path;

fn bars(n: usize) -> Bars {
    let o: Vec<f64> = (0..n).map(|k| 100.0 + (k * 37 % 23) as f64 - (k * 11 % 7) as f64).collect();
    let c: Vec<f64> = o.iter().enumerate().map(|(k, x)| x + (k * 13 % 9) as f64 - 4.0).collect();
    Bars { tf: 3600.0, t: (0..n).map(|k| k as f64 * 3600.0).collect(), h: o.iter().zip(&c).map(|(a, b)| a.max(*b) + 2.0).collect(), l: o.iter().zip(&c).map(|(a, b)| a.min(*b) - 2.0).collect(), o, c, v: vec![1.0; n], ..Default::default() }
}
fn orders(b: &Bars, _: &[f64; 4]) -> Signals { fills(b, |s, t, f| orders::Pine::new(s, t, f, orders::Inputs::default())) }

#[test]
fn a_strategy_becomes_trades_that_do_not_look_ahead() {
    let b = bars(300);
    let g = orders(&b, &[0.0; 4]);
    let f = g.fills.as_ref().unwrap();
    assert!(g.stop.is_empty() && f.len() > 10 && f.iter().any(|x| x.side < 0), "{} {}", g.stop, f.len());
    assert!(f.windows(2).all(|w| w[0].exit.unwrap().0 <= w[1].entry.0));
    assert_eq!(looks_ahead(orders, &b, &[0.0; 4], 3), (0, None));
    // A trade that saw the last bar's value beforehand is caught
    fn peek(b: &Bars, p: &[f64; 4]) -> Signals { let mut g = orders(b, p); if b.t.len() == 300 { g.fills.as_mut().unwrap()[3].side *= -1 } g }
    assert!(looks_ahead(peek, &b, &[0.0; 4], 3).0 > 0);
}

/// Bought in parts or sold in parts is one trade; return = money earned ÷ the largest notional.
#[test]
fn one_position_is_one_trade() {
    let mut b = Broker::new(Conf { capital: 1e6, size: Size::Fixed, qty: 1.0, pyramid: 5.0, fee: Fee::Percent, fee_value: 0.0, slip: 0.0, on_close: false, margin: [0.0; 2], any: false, v6: true, tick: 0.01, lot: 0.001, point: 1.0 });
    let n = f64::NAN;
    for (k, p) in [10.0, 10.0, 20.0, 20.0, 40.0, 40.0, 50.0].into_iter().enumerate() {
        b.on_bar(Bar { t: k as f64, o: p, h: p, l: p, c: p, v: 1.0 }, k as f64);
        match k { 0 => b.entry("A", true, 1.0, n, n, "", 0.0), 1 => b.entry("B", true, 2.0, n, n, "", 0.0), 3 => b.entry("S", false, 1.0, n, n, "", 0.0), _ => {} }
        b.after();
    }
    // 1@10 + 2@20 → turned around at 40: (30 + 40) ÷ 50 = 1.4; the short 1@40 is open and valued −0.25 at 50
    let f = positions(&b.closed, &b.open, 50.0);
    let r = |f: &Fill, x: f64| f.side as f64 * (x / f.entry.1 - 1.0);
    assert_eq!(f.iter().map(|f| (f.side, f.entry.0, f.exit.map(|x| x.0))).collect::<Vec<_>>(), [(1, 1, Some(4)), (-1, 4, None)]);
    assert!((r(&f[0], f[0].exit.unwrap().1) - 1.4).abs() < 1e-9 && (r(&f[1], 50.0) + 0.25).abs() < 1e-9, "{f:?}");
    // Bought again after a sale, it is divided not by the sum of all buys (300) but by the most held at one time (200): 30 ÷ 200
    let mut b = Broker::new(Conf { capital: 1e6, size: Size::Fixed, qty: 1.0, pyramid: 5.0, fee: Fee::Percent, fee_value: 0.0, slip: 0.0, on_close: false, margin: [0.0; 2], any: false, v6: true, tick: 0.01, lot: 0.001, point: 1.0 });
    for (k, p) in [100.0, 100.0, 100.0, 110.0, 100.0, 110.0].into_iter().enumerate() {
        b.on_bar(Bar { t: k as f64, o: p, h: p, l: p, c: p, v: 1.0 }, k as f64);
        match k { 0 => b.entry("A", true, 1.0, n, n, "", 0.0), 1 => b.entry("B", true, 1.0, n, n, "", 0.0), 2 => b.close("A", n, n, false, 0), 3 => b.entry("C", true, 1.0, n, n, "", 0.0), 4 => b.close_all(false, 0), _ => {} }
        b.after();
    }
    let f = positions(&b.closed, &b.open, 110.0);
    assert!(f.len() == 1 && (r(&f[0], f[0].exit.unwrap().1) - 0.15).abs() < 1e-9, "{f:?}");
}

#[test]
fn indicator_plots_become_trades_by_the_chosen_conditions() {
    let b = bars(60);
    let go = |l: &str, s: &str, x: &str, hold: usize| columns(&b, |a, t, f| lang6::Pine::new(a, t, f, lang6::Inputs::default()), l, s, x, hold);
    let f = go("kind>2", "kind<2", "", 0).fills.unwrap();
    assert!(!f.is_empty());
    // Enters at the next open · closes after hold bars
    let f = go("always>25", "", "", 4).fills.unwrap();      // always = 10, 20, 30 … → first true at bar 2
    assert_eq!((f[0].entry, f[0].exit), ((3, b.o[3]), Some((7, b.o[7]))));
    assert_eq!(f[1].entry.0, 7);
    let f = go("always>25", "", "always>45", 0).fills.unwrap();      // told to close at bar 4
    assert_eq!((f.len(), f[0].exit), (1, Some((5, b.o[5]))));
    // The opposite signal = turns around at that open
    let f = go("always<35", "always>35", "", 0).fills.unwrap();
    assert_eq!(f.iter().map(|x| (x.side, x.entry.0, x.exit.map(|e| e.0))).collect::<Vec<_>>(), [(1, 1, Some(4)), (-1, 4, None)]);
    let e = go("nothing_there>1", "", "", 1).stop;
    assert!(e.contains("nothing_there") && e.contains("always"), "{e}");
}

/// The higher interval gets joined bars, and why a script stopped comes up as it is.
#[test]
fn higher_timeframes_come_from_the_same_bars() {
    let b = bars(50);
    let g = columns(&b, |a, t, f| higher::Pine::new(a, t, f, higher::Inputs::default()), "c2>0", "", "", 1);
    assert!(g.stop.is_empty(), "{}", g.stop);
    assert_eq!(g.fills.unwrap()[0].entry.0, 2);      // a 2h bar first closes at bar 1
    // Asked for another symbol, it does not hand out this one's bars instead
    let g = columns(&b, |a, t, f| { assert!(f.bars("LAB:COIN", "120").is_ok_and(|x| x.len() == 25) && f.bars("OTHER:COIN", "120").is_err_and(|e| e.contains("OTHER:COIN"))); higher::Pine::new(a, t, f, higher::Inputs::default()) }, "c2>0", "", "", 1);
    assert!(g.stop.is_empty(), "{}", g.stop);
}

const STRAT: &str = "//@version=6\nstrategy('t')\nif close > open\n    strategy.entry('L', strategy.long)\n";
const IND: &str = "//@version=6\nindicator('t')\nplot(ta.rsi(close, 14), 'RSI')\n";
fn ask() -> Ask { Ask { from: "x y-1.pine".into(), name: "x_y_1".into(), ..Default::default() } }

#[test]
fn import_writes_a_candidate_or_says_what_is_missing() {
    assert_eq!((name(Path::new("/a/My Script (v2).pine")), name(Path::new("3주.pine"))), ("my_script_v2".into(), "p_3".into()));
    let (code, thin) = texts(&ask(), STRAT).unwrap();
    assert!(code.contains("impl Script for Pine") && thin.contains("pine::fills(b") && thin.contains("id: \"x_y_1\""));
    let e = |a: Ask, s: &str| texts(&a, s).unwrap_err();
    assert!(e(Ask { long: "RSI<30".into(), ..ask() }, STRAT).contains("strategy()"));
    assert!(e(ask(), IND).contains("RSI"));
    assert!(e(Ask { long: "RSI<30".into(), ..ask() }, IND).contains("--exit"));
    assert!(e(Ask { long: "MACD<30".into(), hold: 3, ..ask() }, IND).contains("MACD"));
    assert!(texts(&Ask { long: "RSI<30".into(), hold: 3, ..ask() }, IND).unwrap().1.contains("pine::columns(b"));
    assert!(e(ask(), "//@version=6\nstrategy('t')\nx = ta.nothing(close)\n").contains("line 3"));
}

/// The places for registration are in the two mod.rs of today, and the same name cannot be put in twice.
#[test]
fn registration_fits_the_real_files() {
    let read = |p: &str| std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(p)).unwrap();
    let (p, c) = (read("pine/mod.rs"), read("candidates/mod.rs"));
    let (np, nc) = registered("x_y", &p, &c).unwrap();
    assert!(np.contains("pub mod x_y;") && nc.contains("pub mod x_y;") && nc.contains("&[&x_y::IT, "));
    assert!(registered("x_y", &np, &c).is_err() && registered("old", &p, &format!("pub mod old;\n{c}")).is_err() && registered("z", "", &c).is_err());
}

/// A converted file uses only the runtime (it has no way to call files, network or commands). house_rules looks only at candidates/.
#[test]
fn imported_code_only_uses_the_runtime() {
    let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/pine");
    let clean = |t: &str| t.lines().map(str::trim_start).filter(|l| !l.starts_with("//")).filter(|l| l.starts_with("use ") || l.contains("extern") || l.contains("unsafe") || l.contains("std::")).filter(|l| !["use at_pine::broker::{Broker, Conf, Fee, Size};", "use at_pine::{rt::*, ta};", "use std::rc::Rc;"].contains(l)).map(String::from).collect::<Vec<_>>();
    assert_eq!(clean(&std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../at-pine/tests/gen/lang6.rs")).unwrap()), Vec::<String>::new());
    assert_eq!(clean("use std::fs;\n  std::process::exit(1)").len(), 2);
    for p in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()).filter(|p| !p.ends_with("mod.rs") && !p.ends_with("import.rs")) { assert_eq!(clean(&std::fs::read_to_string(&p).unwrap()), Vec::<String>::new(), "{}", p.display()) }
}

/// The comparison with TradingView looks at net profit and trade count together.
#[test]
fn a_match_needs_the_profit_and_the_trades() {
    use at_lab::survey::same;
    assert!(same((100.0, 10.0, 1.0), (101.9, 11.0)) && same((100.0, 10.0, 0.0), (100.0, 9.0)) && same((0.4, 10.0, 0.0), (-0.3, 10.0)));
    assert!(!same((100.0, 10.0, 0.0), (103.0, 10.0)));
    assert!(!same((-0.38, 5.0, 0.0), (-0.33, 32.0)) && !same((f64::NAN, 10.0, 0.0), (1.0, 10.0)));
}

const FIXED: Conf = Conf { capital: 1e6, size: Size::Fixed, qty: 1.0, pyramid: 1.0, fee: Fee::Percent, fee_value: 0.0, slip: 0.0, on_close: false, margin: [0.0; 2], any: false, v6: true, tick: 0.01, lot: 0.001, point: 1.0 };

/// Half taken as profit on the bar of the entry, one position is still one trade: 2@100 → 105 (bar 1) + 120 (bar 2) = (5 + 20) ÷ 200.
#[test]
fn a_part_closed_on_the_entry_bar_stays_in_the_same_trade() {
    let mut b = Broker::new(FIXED);
    let n = f64::NAN;
    for (k, x) in [[100.0, 100.0, 100.0, 100.0], [100.0, 106.0, 100.0, 104.0], [104.0, 120.0, 104.0, 118.0]].into_iter().enumerate() {
        b.on_bar(Bar { t: k as f64, o: x[0], h: x[1], l: x[2], c: x[3], v: 1.0 }, k as f64);
        if k == 0 { b.entry("L", true, 2.0, n, n, "", 0.0); b.exit("T1", "L", 1.0, n, [n, 105.0, n, n], [n; 3]); b.exit("T2", "L", 1.0, n, [n, 120.0, n, n], [n; 3]) }
        b.after();
    }
    let f = positions(&b.closed, &b.open, 118.0);
    assert_eq!(f.len(), 1, "{f:?}");
    assert!((f[0].exit.unwrap().1 / f[0].entry.1 - 1.125).abs() < 1e-9, "{f:?}");
}

/// The exit price of a trade closed at the open equals that open to the bit (multiplied by the tick again it would be 100.07000000000001).
#[test]
fn a_market_exit_is_priced_at_that_open_to_the_bit() {
    let mut b = Broker::new(FIXED);
    let n = f64::NAN;
    for (k, p) in [100.0, 100.0, 100.07, 100.07].into_iter().enumerate() {
        b.on_bar(Bar { t: k as f64, o: p, h: p, l: p, c: p, v: 1.0 }, k as f64);
        match k { 0 => b.entry("L", true, n, n, n, "", 0.0), 1 => b.close("L", n, n, false, 0), _ => {} }
        b.after();
    }
    assert_eq!(positions(&b.closed, &b.open, 100.07)[0].exit, Some((2, 100.07)));
}

/// Even when the first bar has few decimals, a market order fills at that bar's open. Only what closed on a line inside a bar is counted.
#[test]
fn fills_are_not_snapped_to_a_grid_guessed_from_the_first_bar() {
    let mut b = bars(300);
    for v in [&mut b.o, &mut b.h, &mut b.l, &mut b.c] { for x in v.iter_mut() { *x = (*x / 40.0 * 1e4).round() / 1e4 + 0.0037 } }
    (b.o[0], b.h[0], b.l[0], b.c[0]) = (2.5, 2.5, 2.5, 2.5);
    assert_eq!(b.places(), 1e-4);
    let g = orders(&b, &[0.0; 4]);
    let f = g.fills.as_ref().unwrap();
    assert!((f[0].entry.1 - b.o[f[0].entry.0]).abs() < 1e-9, "open {} but {}", b.o[f[0].entry.0], f[0].entry.1);
    assert_eq!(g.inside, 0);      // the values are small and never touch the stop and take-profit lines (−3, +5) = all are market orders
    let mut b = bars(300);
    for k in 0..300 { let o = 100.0 + (k % 3) as f64; (b.o[k], b.h[k], b.l[k], b.c[k]) = (o, o + 9.0, o - 9.0, o) }      // the open is inside the lines, high and low outside = touched inside the bar
    let g = orders(&b, &[0.0; 4]);
    let f = g.fills.as_ref().unwrap();
    let lines = f.iter().filter_map(|f| f.exit).filter(|(k, x)| (x - b.o[*k]).abs() > 1e-9 && (x - b.c[*k]).abs() > 1e-9).count();
    assert!(lines > 0 && g.inside >= lines, "{} {lines} {}", g.inside, f.len());
}
