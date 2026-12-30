//! The paper engine of the strategy files (at_engines::plugin): what it does with a script's answers, when it does nothing, and what still holds when the script or the file is gone. Scripts written by hand, answers worked out by hand.
use at_engines::plugin::{rehearse, General, Held};
use at_engines::plugins::{Make, Plugin};
use at_engines::{build_live, build_replay};
use at_pine::broker::{Broker, Conf, Fee, Size};
use at_pine::rt::{Script, S};
use at_pine::Bar;
use at_runtime::data::Candle;
use at_runtime::ledger::Ledger;
use at_runtime::perp::{PerpRules, PerpWallet};
use at_runtime::replay::{Ctx, Engine};
use at_runtime::risk::{Risk, RiskLimits};
use at_runtime::store::BarStore;
use at_runtime::wallet::SpotWallet;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const N: f64 = f64::NAN;
const H: i64 = 3_600_000;
const T0: i64 = 1_704_067_200_000;      // 2024-01-01
const Y: &str = "COINUSDT";
fn conf() -> Conf { Conf { capital: 1000.0, size: Size::Fixed, qty: 1.0, pyramid: 0.0, fee: Fee::Percent, fee_value: 0.0, slip: 0.0, on_close: false, margin: [0.0; 2], any: false, v6: true, tick: 0.01, lot: 1e-8, point: 1.0 } }
/// Orders by bar number; plots = [close].
struct Hand { b: Broker, n: f64, f: fn(usize, &mut Broker) }
impl Script for Hand {
    fn plots(&self) -> &'static [S] { &["close"] }
    fn bar(&mut self, b: Bar, out: &mut Vec<f64>) { self.b.on_bar(b, self.n); (self.f)(self.n as usize, &mut self.b); self.b.after(); self.n += 1.0; out.push(b.c) }
    fn broker(&self) -> &Broker { &self.b }
}
macro_rules! hand { ($f:expr) => { (|_, _, _| Box::new(Hand { b: Broker::new(conf()), n: 0.0, f: $f })) as Make } }
fn long(b: &mut Broker) { b.entry("L", true, N, N, N, "", 0.0) }
fn short(b: &mut Broker) { b.entry("S", false, N, N, N, "", 0.0) }
fn flat(b: &mut Broker) { b.close("L", N, N, false, 0); b.close("S", N, N, false, 0) }
/// The whole holding out at these prices (NaN = none).
fn lines(b: &mut Broker, id: &'static str, limit: f64, stop: f64) { b.exit("X", id, N, N, [N, limit, N, stop], [N; 3]) }
fn file(market: &'static str, make: Make) -> Plugin { Plugin { file: "x.pine", name: "hand", what: "", market, interval: "1h", long: "", short: "", exit: "", hold: 0, strategy: true, line: 1, hash: "aa", why: &[], paper: &[], make: Some(make) } }

fn spec(market: &str) -> Value {
    json!({"strategy": "hand", "name": "hand_binance_coin_1h", "plugin": {"file": "x.pine", "hash": "aa"}, "coin": "COIN", "interval": "1h", "bar_seconds": 3600, "sector": "satellite", "max_position_pct": 1.0, "catastrophic_sl_pct": 0.2, "emergency_stop": true, "deploy_frac": 1.0, "multiplier": 1.0,
           "insts": {"COIN": {"id": "BINANCE:COINUSDT.X", "symbol": Y, "venue": "binance", "market": market, "asset_class": "crypto", "currency": "USDT", "base": "COIN"}}})
}
/// Bars that open where the last one closed, 1 up and down around the body.
fn bars(c: &[f64]) -> Vec<Bar> { c.iter().enumerate().map(|(i, c1)| { let o = if i == 0 { *c1 } else { c[i - 1] }; Bar { t: (T0 + i as i64 * H) as f64, o, h: o.max(*c1) + 1.0, l: o.min(*c1) - 1.0, c: *c1, v: 1.0 } }).collect() }
fn store(b: &[Bar]) -> BarStore {
    let t: Vec<i64> = b.iter().map(|b| b.t as i64).collect();
    let col = |f: fn(&Bar) -> f64| b.iter().map(f).collect::<Vec<f64>>();
    BarStore::from_rows(H, &t, &t.iter().map(|t| t + H).collect::<Vec<_>>(), [&col(|b| b.o), &col(|b| b.h), &col(|b| b.l), &col(|b| b.c), &col(|b| b.v)]).unwrap()
}
struct Run { e: General, cx: Ctx, dir: PathBuf }
impl Run {
    fn new(tag: &str, x: Option<&Plugin>, market: &str, b: &[Bar]) -> Run { Run::with(&spec(market), tag, x, market, b) }
    fn with(v: &Value, tag: &str, x: Option<&Plugin>, market: &str, b: &[Bar]) -> Run {
        let dir = std::env::temp_dir().join(format!("at_plugin_{tag}_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();      // left by a run that was cut off
        std::fs::create_dir_all(&dir).unwrap();
        Run::spec_on(v, dir, x, market, b)
    }
    /// The same ledger again: a restart.
    fn on(dir: PathBuf, x: Option<&Plugin>, market: &str, b: &[Bar]) -> Run { Run::spec_on(&spec(market), dir, x, market, b) }
    fn spec_on(v: &Value, dir: PathBuf, x: Option<&Plugin>, market: &str, b: &[Bar]) -> Run {
        let e = General::new(v, x).unwrap();
        let mut risk = Risk::new(1000.0, RiskLimits { max_orders_per_minute: 30, max_notional_per_coin_usd: 2000.0, max_positions_per_strategy: 5 });
        risk.set_engine_ledger(e.name(), 1000.0);
        let mut cx = Ctx::bare(SpotWallet::new([("USDT".into(), 1000.0)].into(), 0.001, 0.0, 0.0), risk);
        cx.depth_usd = 1e9;
        if market == "perp" { cx.perps.insert(e.name().into(), (PerpWallet::new(1000.0, PerpRules { qty_step: 0.0, qty_digits: None, min_cost: 0.0, min_base: 0.0, fee: 0.0004, tiers: vec![], tier_by_qty: false, liq_fee: Some(0.0125) }, 0.0, 0.0), "w".into())); }
        cx.ledger = Some((Ledger::open(&dir.join("t.db"), &dir.join("p.db")).unwrap(), "w".into()));
        cx.stores.insert(("BINANCE:COINUSDT.X".into(), "1h".into()), store(b));
        cx.market.add_bars_path(Y, 3600, &b.iter().map(|b| Candle { t: b.t / 1e3, open: b.o, high: b.h, low: b.l, close: b.c, volume: 1.0 }).collect::<Vec<_>>(), 24);
        let mut r = Run { e, cx, dir };
        let mine = r.cx.restore(&r.e.name().to_string(), "2020-01-01").unwrap();
        r.e.restore(&mine).unwrap();
        r
    }
    /// The close of bar k (0 = the first).
    fn close(&mut self, k: usize) -> Result<(), String> { self.cx.clock.set((T0 + (k as i64 + 1) * H) as f64 / 1e3 + 8.0); self.e.on_bar_close(&mut self.cx) }
    fn to(&mut self, a: usize, z: usize) { for k in a..=z { self.close(k).unwrap() } }
    fn held(&self) -> Option<(bool, f64, Option<f64>)> { self.e.guard_targets().first().map(|g| (g.pos.side == at_core::guard::Side::Long, (g.pos.stop.unwrap() * 100.0).round() / 100.0, g.pos.take_profit)) }
    fn why(&self) -> Vec<String> { self.cx.trades.iter().map(|t| t["metadata"]["reason"].as_str().unwrap().into()).collect() }
    fn told(&self, w: &str) -> bool { self.cx.notes.iter().any(|n| n.1.contains(w)) }
    fn done(self) { std::fs::remove_dir_all(self.dir).unwrap() }
}

#[test]
fn it_buys_where_the_script_opens_and_sells_where_it_is_flat() {
    let b = bars(&[100.0, 101.0, 102.0, 103.0, 104.0, 105.0, 106.0]);
    let x = file("spot", hand!(|k, b| match k { 1 => long(b), 4 => flat(b), _ => {} }));
    let mut r = Run::new("plain", Some(&x), "spot", &b);
    r.to(0, 0);
    assert_eq!(r.held(), None);
    r.to(1, 1);
    // half of the capital at the next open (the close of bar 1), the emergency stop 20% below what was paid (0.05% more: the paper wallet's impact), no limit
    assert_eq!(r.held(), Some((true, 80.84, None)));
    assert_eq!(r.e.open_rows()[0]["size_usd"], 500.0);
    r.close(1).unwrap();      // the same close again (a late bar of this hour): judged already
    assert_eq!(r.e.open_ids().len(), 1);
    r.to(2, 3);
    assert_eq!((r.why().len(), r.held()), (0, Some((true, 80.84, None))));
    r.to(4, 5);
    assert_eq!((r.why(), r.held()), (vec!["signal".to_string()], None));
    let t = &r.cx.trades[0];
    assert_eq!((t["opened_at"].as_str().unwrap(), t["closed_at"].as_str().unwrap(), t["metadata"]["exit_price"].as_f64()), ("2024-01-01T02:00:08", "2024-01-01T05:00:08", Some(104.0 * 0.9995)));
    let (p, q) = (t["pnl_usd"].as_f64().unwrap(), t["quantity"].as_f64().unwrap());
    let fees: f64 = ["entry_fee_usd", "exit_fee_usd"].iter().map(|k| t["metadata"][k].as_f64().unwrap()).sum();
    assert!((p - ((104.0 * 0.9995 - 101.0 * 1.0005) * q - fees)).abs() < 1e-9 && (0.9..1.1).contains(&fees), "{t}");      // 0.1% of about 500, twice
    r.done();
}

/// Four ways to miss the opening bar. Nothing is bought at a later one, however long the script holds.
#[test]
fn an_entry_that_was_missed_is_not_taken_later() {
    let b = bars(&[100.0; 8]);
    let x = file("spot", hand!(|k, b| if k == 1 { long(b) }));
    let miss = |tag: &str, before: fn(&mut Ctx), after: fn(&mut Ctx), told: &str| {
        let mut r = Run::new(tag, Some(&x), "spot", &b);
        r.to(0, 0);
        before(&mut r.cx);
        r.to(1, 1);
        assert_eq!(r.held(), None, "{tag}");
        after(&mut r.cx);
        r.to(2, 6);
        assert_eq!((r.held(), r.why().len()), (None, 0), "{tag}");
        assert_eq!(r.told(told), !told.is_empty(), "{tag}: {:?}", r.cx.notes);
        r.done();
    };
    miss("blocked", |cx| cx.entry_block = Some("paused".into()), |cx| cx.entry_block = None, "");
    miss("stale", |cx| cx.stale = true, |cx| cx.stale = false, "of a bar that closed before the restart");
    miss("book", |cx| { cx.market.overrides.insert(Y.into(), 0.0); }, |cx| { cx.market.overrides.remove(Y); }, "no order book came");
    miss("risk", |cx| cx.risk.register_open("other", "other", "COIN", 1900.0), |cx| { cx.risk.record_close("other", 0.0); }, "");      // the shared limit per coin
    // and a restart in between: the first close it judges is one bar later
    let mut r = Run::new("restart", Some(&x), "spot", &b);
    r.to(2, 6);
    assert_eq!((r.held(), r.why().len()), (None, 0));
    r.done();
}

#[test]
fn a_perpetual_turns_around_by_closing_first_and_pays_its_funding() {
    let b = bars(&[100.0, 100.0, 90.0, 80.0, 85.0, 90.0]);
    let x = file("perp", hand!(|k, b| match k { 0 => long(b), 2 => short(b), 4 => flat(b), _ => {} }));
    let mut r = Run::new("flip", Some(&x), "perp", &b);
    r.cx.funding.insert(Y.into(), vec![(T0 + 2 * H, 0.001), (T0 + 4 * H, 0.002)]);
    r.to(0, 0);
    assert_eq!(r.held(), Some((true, 80.04, None)));
    r.to(1, 2);
    assert_eq!((r.held(), r.why()), (Some((false, 107.95, None)), vec!["signal".to_string()]));      // short from 90: the emergency stop is above
    r.to(3, 5);
    assert_eq!((r.held(), r.why().len()), (None, 2));
    let get = |i: usize, k: &str| r.cx.trades[i]["metadata"][k].as_f64().unwrap();
    let (a, z) = (&r.cx.trades[0], &r.cx.trades[1]);
    let q = [a, z].map(|t| t["quantity"].as_f64().unwrap());
    assert!((get(0, "funding_usd") + 0.001 * 100.05 * q[0]).abs() < 1e-9 && (get(1, "funding_usd") - 0.002 * 89.955 * q[1]).abs() < 1e-9, "a long pays a positive rate, a short is paid: {a} {z}");
    assert!((a["pnl_usd"].as_f64().unwrap() - ((89.955 - 100.05) * q[0] - (100.05 + 89.955) * q[0] * 0.0004 + get(0, "funding_usd"))).abs() < 1e-9);
    assert!((get(1, "gross_usd") - (89.955 - 85.0 * 1.0005) * q[1]).abs() < 1e-9 && z["metadata"]["side"] == "short");
    assert!((q[0] * 100.05 - 500.0).abs() < 1e-9 && q[1] * 89.955 < 475.0);      // half of the capital, 1x
    r.done();
}

#[test]
fn on_spot_a_short_is_flat() {
    let b = bars(&[100.0; 7]);
    let x = file("spot", hand!(|k, b| match k { 0 => long(b), 2 => short(b), 4 => long(b), _ => {} }));
    let mut r = Run::new("spot", Some(&x), "spot", &b);
    r.to(0, 2);
    assert_eq!((r.held(), r.why()), (None, vec!["signal".to_string()]));
    r.to(3, 5);
    assert_eq!((r.held().is_some(), r.why().len()), (true, 1));
    r.done();
}

#[test]
fn the_scripts_prices_are_watched_and_move_only_at_bar_closes() {
    let b = bars(&[100.0, 100.0, 100.0, 110.0, 110.0, 110.0, 110.0]);
    let x = file("spot", hand!(|k, b| { if k == 0 { long(b) } if k == 1 { lines(b, "L", N, 70.0) } if k == 2 { lines(b, "L", 130.0, 90.0) } if k == 3 { lines(b, "L", 125.0, 105.0) } }));
    let mut r = Run::new("lines", Some(&x), "spot", &b);
    let saved = |r: &Run| -> Value { let s: String = rusqlite::Connection::open(r.dir.join("t.db")).unwrap().query_row("SELECT engine_state FROM open_positions", [], |x| x.get(0)).unwrap(); serde_json::from_str(&s).unwrap() };
    r.to(0, 1);
    assert_eq!(r.held(), Some((true, 80.04, None)));      // the script's stop is farther than the emergency stop
    r.to(2, 2);
    assert_eq!(r.held(), Some((true, 90.0, Some(130.0))));
    assert_eq!((saved(&r)["sl_price"].as_f64(), saved(&r)["tp_price"].as_f64()), (Some(90.0), Some(130.0)));
    // a restart in the middle: the lines are there before any bar is judged, then the next close moves them
    let dir = r.dir.clone();
    drop(r);
    let mut r = Run::on(dir, Some(&x), "spot", &b);
    assert_eq!(r.held(), Some((true, 90.0, Some(130.0))));
    r.cx.stale = true;      // the close judged first is one from before the restart: no entry, but the holding is looked after
    r.to(3, 3);
    assert_eq!(r.held(), Some((true, 105.0, Some(125.0))));
    let pid = r.e.open_ids()[0].clone();
    r.e.guard_close(&mut r.cx, &pid, at_core::guard::Reason::Stop).unwrap();
    assert_eq!(r.why(), ["stop"]);
    r.cx.stale = false;
    r.to(4, 6);
    // the opening bar's close judged again after its stop was hit: not bought twice
    let mut one = Run::new("twice", Some(&x), "spot", &b);
    one.to(0, 0);
    one.e.guard_close(&mut one.cx, "", at_core::guard::Reason::Stop).unwrap();
    one.close(0).unwrap();
    assert_eq!((one.held(), one.why().len()), (None, 1));
    one.done();
    assert_eq!(r.held(), None);      // the script still thinks it holds: not bought back
    r.done();
    // the emergency stop and the limit by their own names
    for (k, why, name) in [(1, at_core::guard::Reason::Stop, "catastrophic_sl"), (2, at_core::guard::Reason::TakeProfit, "take_profit")] {
        let mut r = Run::new("names", Some(&x), "spot", &b);
        r.to(0, k);
        r.e.guard_close(&mut r.cx, "", why).unwrap();
        assert_eq!(r.why(), [name]);
        r.done();
    }
}
/// Switched off: only the script's own stop is watched, also after a restart; without one there is no stop, and a perpetual is still watched for liquidation.
#[test]
fn a_switched_off_emergency_stop_leaves_only_the_scripts() {
    let b = bars(&[100.0; 6]);
    let off = |market: &str| { let mut v = spec(market); v["emergency_stop"] = json!(false); v };
    for (market, make, far) in [("spot", hand!(|k, b| { if k == 0 { long(b) } if k == 1 { lines(b, "L", N, 70.0) } }), 70.0), ("perp", hand!(|k, b| { if k == 0 { short(b) } if k == 1 { lines(b, "S", N, 140.0) } }), 140.0)] {
        let x = file(market, make);
        let mut r = Run::with(&off(market), "off", Some(&x), market, &b);
        r.to(0, 0);
        let stop = |r: &Run| r.e.guard_targets()[0].pos.stop;
        assert_eq!((r.e.open_ids().len(), stop(&r)), (1, None), "{market}");
        let dir = r.dir.clone();
        drop(r);
        let mut r = Run::spec_on(&off(market), dir, Some(&x), market, &b);
        assert_eq!((r.e.open_ids().len(), stop(&r)), (1, None), "{market}");
        r.to(1, 1);
        assert_eq!(stop(&r), Some(far), "{market}");      // farther than 20%: nothing nearer hangs next to it
        r.e.guard_close(&mut r.cx, "", at_core::guard::Reason::Stop).unwrap();
        assert_eq!(r.why(), ["stop"], "{market}");
        r.done();
    }
    let x = file("perp", hand!(|k, b| if k == 0 { short(b) }));
    let mut r = Run::with(&off("perp"), "off_liq", Some(&x), "perp", &b);
    r.cx.funding.insert(Y.into(), vec![(T0, 0.0)]);
    r.to(0, 0);
    r.cx.market.overrides.insert(Y.into(), 400.0);
    r.e.margin(&mut r.cx).unwrap();
    assert_eq!((r.why(), r.e.open_ids().len()), (vec!["liquidated".to_string()], 0));
    r.done();
}
/// A stop given in ticks counts from the entry: from the price that was paid, not from the last close.
#[test]
fn prices_counted_from_the_entry_use_the_real_one() {
    let mut b = bars(&[100.0, 100.0, 100.0]);
    b[1].o = 104.0;
    b[1].h = 105.0;
    let x = file("spot", hand!(|k, b| if k == 0 { long(b); b.exit("X", "L", N, N, [200.0, N, 100.0, N], [N; 3]) }));
    let mut r = Run::new("ticks", Some(&x), "spot", &b);
    r.to(0, 0);
    assert_eq!(r.held(), Some((true, 103.05, Some(106.05))));
    r.done();
}

#[test]
fn a_holding_the_script_does_not_know_is_closed_at_the_next_bar() {
    let b = bars(&[100.0; 5]);
    let x = file("spot", hand!(|k, b| if k == 0 { long(b) }));
    let mut r = Run::new("unknown", Some(&x), "spot", &b);
    r.to(0, 1);
    let dir = r.dir.clone();
    drop(r);
    let y = file("spot", hand!(|_, _| {}));      // the file now says something else
    let mut r = Run::on(dir, Some(&y), "spot", &b);
    assert!(r.held().is_some());
    r.cx.stale = true;
    r.to(2, 2);
    assert_eq!((r.why(), r.held()), (vec!["signal".to_string()], None));
    r.done();
}

/// The script stops: an error of this engine, every time; what is held keeps its stop. One that is well again goes on.
#[test]
fn a_script_that_stops_is_a_fault_and_the_holding_keeps_its_protection() {
    let mut b = bars(&[100.0; 6]);
    let x = file("spot", hand!(|k, b| match k { 0 => long(b), 2 => panic!("array index"), _ => {} }));
    let mut r = Run::new("panic", Some(&x), "spot", &b);
    r.to(0, 1);
    for k in 2..4 { let e = r.close(k).unwrap_err(); assert!(e.contains("the script stopped") && e.contains("array index"), "{e}") }
    assert_eq!((r.held(), r.why().len()), (Some((true, 80.04, None)), 0));
    r.done();
    // something the engine cannot do, only once it happens
    let y = file("spot", hand!(|k, b| match k { 0 => long(b), 2 => b.close("L", N, 50.0, false, 0), _ => {} }));
    let mut r = Run::new("odd", Some(&y), "spot", &b);
    r.to(0, 1);
    assert!(r.close(2).unwrap_err().contains(at_pine::broker::PART));
    assert!(r.held().is_some());
    r.done();
    // a price that is not a number never reaches a decision
    b[3].c = N;
    let z = file("spot", hand!(|k, b| match k { 0 => long(b), 2 => flat(b), _ => {} }));
    let mut r = Run::new("nan", Some(&z), "spot", &b);
    r.to(0, 1);
    r.cx.clock.set((T0 + 4 * H) as f64 / 1e3 + 8.0);
    assert!(r.e.on_bar_close(&mut r.cx).unwrap_err().contains("the script stopped"));
    assert_eq!(r.held(), Some((true, 80.04, None)));
    r.done();
}

/// No bar yet: nothing is decided, and the bar is judged when it comes.
#[test]
fn a_bar_that_is_not_there_is_waited_for() {
    let b = bars(&[100.0; 4]);
    let x = file("spot", hand!(|k, b| if k == 1 { long(b) }));
    let mut r = Run::new("late", Some(&x), "spot", &b[..1]);
    r.to(0, 1);
    assert_eq!(r.held(), None);
    r.cx.stores.insert(("BINANCE:COINUSDT.X".into(), "1h".into()), store(&b[..2]));
    r.to(1, 1);
    assert!(r.held().is_some());
    r.done();
}

/// The file is gone (or no longer one this spec can use) while something is held: nothing is opened, the stop is watched, the next bar close closes it.
#[test]
fn without_its_file_the_engine_only_closes() {
    let b = bars(&[100.0; 6]);
    let x = file("perp", hand!(|k, b| match k { 0 => long(b), 3 => flat(b), 4 => long(b), _ => {} }));
    let other = [Plugin { paper: &["adds to a holding"], ..file("perp", hand!(|_, _| {})) }, file("spot", hand!(|_, _| {})), Plugin { interval: "4h", ..file("perp", hand!(|_, _| {})) }, Plugin { make: None, ..file("perp", hand!(|_, _| {})) }];
    for (i, y) in [None, Some(&other[0]), Some(&other[1]), Some(&other[2]), Some(&other[3])].into_iter().enumerate() {
        let mut r = Run::new("gone", Some(&x), "perp", &b);
        r.to(0, 0);
        let dir = r.dir.clone();
        drop(r);
        let mut r = Run::on(dir, y, "perp", &b);
        assert_eq!(r.held(), Some((true, 80.04, None)), "{i}");
        r.to(1, 1);
        assert_eq!((r.why(), r.held()), (vec!["script_gone".to_string()], None), "{i}");
        assert!(r.told("closing"), "{i}: {:?}", r.cx.notes);
        r.to(2, 5);
        assert_eq!((r.why().len(), r.held()), (1, None), "{i}");
        r.done();
    }
}
/// The live program opens such a spec although no strategy of that name is registered; without the mark it is still an unknown strategy.
#[test]
fn a_spec_of_a_file_taken_out_still_gets_an_engine() {
    let d = std::env::temp_dir().join(format!("at_plugin_live_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let mut v = spec("spot");
    for (k, x) in [("seed_usd", json!(100.0)), ("initial_capital", json!(1000.0)), ("wallet", json!({"USDT": 100.0})), ("wallet_key", json!("w")), ("spot_fee", json!(0.001)), ("latency_mean_bps", json!(0.0)), ("latency_jitter_bps", json!(0.0)),
                   ("limits", json!({"max_orders_per_minute": 30, "max_notional_per_coin_usd": 2000.0, "max_positions_per_strategy": 5}))] { v[k] = x }
    let open = |v: &Value| build_live(v, Path::new("/no"), "http://127.0.0.1:9", &d.join("t.db")).map(|x| x.0.name().to_string());
    assert_eq!(open(&v).unwrap(), "hand_binance_coin_1h");
    assert!(build_replay(&[v.clone()], &d).is_err());
    v.as_object_mut().unwrap().remove("plugin");
    assert!(open(&v).unwrap_err().contains("unknown strategy"));
    std::fs::remove_dir_all(d).unwrap();
}

/// Two orders that cannot be sold at once: no book now, sold on the next tick for the same reason; the flip's new side is told as missed.
#[test]
fn a_close_that_fails_is_tried_again() {
    let b = bars(&[100.0; 6]);
    let x = file("spot", hand!(|k, b| match k { 0 => long(b), 2 => flat(b), _ => {} }));
    let mut r = Run::new("again", Some(&x), "spot", &b);
    r.to(0, 1);
    r.cx.depth_usd = 0.0;
    let half = std::mem::take(&mut r.cx.market);
    r.to(2, 2);
    assert_eq!((r.why().len(), r.cx.unsold.len()), (0, 1));
    (r.cx.market, r.cx.depth_usd) = (half, 1e9);
    r.e.redo(&mut r.cx).unwrap();
    assert_eq!((r.why(), r.held()), (vec!["signal".to_string()], None));
    r.done();
}

#[test]
fn a_liquidated_holding_is_closed_in_the_ledger() {
    let b = bars(&[100.0, 100.0, 100.0]);
    let x = file("perp", hand!(|k, b| if k == 0 { short(b) }));
    let mut r = Run::new("liq", Some(&x), "perp", &b);
    r.cx.funding.insert(Y.into(), vec![(T0, 0.0)]);
    r.to(0, 0);
    assert!(r.e.margin(&mut r.cx).unwrap().is_some());
    assert_eq!(r.why().len(), 0);
    r.cx.market.overrides.insert(Y.into(), 400.0);
    r.e.margin(&mut r.cx).unwrap();
    assert_eq!((r.why(), r.held()), (vec!["liquidated".to_string()], None));
    r.done();
    let y = file("spot", hand!(|_, _| {}));
    let mut r = Run::new("nomargin", Some(&y), "spot", &b);
    assert_eq!(r.e.margin(&mut r.cx).unwrap(), None);
    r.done();
}

#[test]
fn a_spec_without_a_real_emergency_stop_is_refused() {
    let x = file("spot", hand!(|_, _| {}));
    for bad in [json!(0.0), json!(1.0), json!(-0.1), json!(null)] { let mut v = spec("spot"); v["catastrophic_sl_pct"] = bad.clone(); assert!(General::new(&v, Some(&x)).is_err(), "{bad}") }
    for bad in [json!(null), json!("off"), json!(0)] { let mut v = spec("spot"); v["emergency_stop"] = bad.clone(); assert!(General::new(&v, Some(&x)).is_err(), "{bad}") }
    let b = bars(&[100.0; 2]);
    let mut v = spec("spot");
    v.as_object_mut().unwrap().remove("emergency_stop");      // a spec that does not say: on
    let mut r = Run::with(&v, "silent", Some(&file("spot", hand!(|k, b| if k == 0 { long(b) }))), "spot", &b);
    r.to(0, 0);
    assert_eq!(r.held(), Some((true, 80.04, None)));
    r.done();
}

fn wave(n: usize) -> Vec<Bar> {
    let mut p = 100.0;
    (0..n).map(|k| { let c = p + ((k * 37 % 23) as f64 - 11.0) / 4.0; let b = Bar { t: (T0 + k as i64 * H) as f64, o: p, h: p.max(c) + ((k * 7) % 5) as f64 / 4.0, l: p.min(c) - ((k * 11) % 7) as f64 / 4.0, c, v: 1.0 }; p = c; b }).collect()
}
/// The whole engine over many bars equals the script's own holdings, to the bar — entries, exits, flips, stops and limits inside bars, on both markets. A missing bar too.
#[test]
fn the_rehearsal_holds_what_the_script_holds() {
    let m = hand!(|k, b| { match k % 13 { 0 => long(b), 5 => b.close("L", N, N, false, 0), 7 => short(b), 11 => b.close("S", N, N, false, 0), _ => {} } if k % 13 == 0 { b.exit("X", "L", N, N, [350.0, N, 250.0, N], [N; 3]) } if k % 13 == 7 { b.exit("Y", "S", N, N, [200.0, N, 300.0, N], [N; 3]) } });
    let mut b = wave(700);
    b.remove(333);
    for market in ["spot", "perp"] {
        let (e, s) = rehearse(&file(market, m), Some(0.9), &b).unwrap();
        let s: Vec<_> = s.into_iter().filter(|x| market == "perp" || x.side > 0).collect();
        let inside = s.iter().filter(|x| x.inside).count();
        assert!(s.len() >= 53 && inside > 20 && inside < s.len(), "{market} {} {inside}", s.len());
        assert_eq!(e.iter().map(|h| (h.side, h.from, h.to)).collect::<Vec<_>>(), s.iter().map(|x| (x.side, x.from, x.to)).collect::<Vec<_>>(), "{market}");
        for why in ["signal", "stop", "take_profit"] { assert!(e.iter().any(|h| h.why == why), "{why}") }
    }
    // an emergency stop the script does not know of shows as a difference with its name
    let b = bars(&[100.0, 100.0, 70.0, 70.0, 70.0]);
    let (e, s) = rehearse(&file("spot", hand!(|k, b| if k == 0 { long(b) })), Some(0.2), &b).unwrap();
    assert_eq!((e, s[0].to), (vec![Held { side: 1, from: 1, to: Some(2), why: "catastrophic_sl".into() }], None));
    let (e, s) = rehearse(&file("spot", hand!(|k, b| if k == 0 { long(b) })), None, &b).unwrap();      // switched off: the same as the script
    assert_eq!((e, s[0].to), (vec![Held { side: 1, from: 1, to: None, why: String::new() }], None));
    // what the engine cannot do is said, not rehearsed
    assert!(rehearse(&file("spot", hand!(|k, b| match k { 0 => long(b), 2 => b.close("L", N, 50.0, false, 0), _ => {} })), Some(0.2), &b).unwrap_err().contains(at_pine::broker::PART));
}
