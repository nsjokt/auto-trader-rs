//! Checking results — puts in failures, empty, short and odd answers and looks whether they show as errors instead of hiding. An answer that says it worked is not believed either.
#[path = "../../at-engines/tests/common/stop.rs"]
mod stop;
use arrow_array::{ArrayRef, Float64Array, Int64Array, RecordBatch, TimestampNanosecondArray};
use at_runtime::clock::SimClock;
use at_runtime::data::{read_cols, read_funding};
use at_runtime::direct::{self, Res};
use at_runtime::ledger::Ledger;
use at_runtime::limits::Limits;
use at_runtime::live::{run, Cfg, Time};
use at_runtime::perp::{PerpRules, PerpWallet};
use at_runtime::quotes::Quotes;
use at_runtime::replay::{Ctx, Engine, GuardTarget, Series};
use at_runtime::risk::{check_l0, RestoredOpen, Risk, RiskLimits, L0};
use at_runtime::store::BarStore;
use at_runtime::wallet::SpotWallet;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn dir(n: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("at_verify_{n}_{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

// ── Ledger, wallet, limits ──

#[test]
fn a_wallet_with_a_missing_number_is_never_saved() {
    let d = dir("nan");
    let l = Ledger::open(&d.join("t.db"), &d.join("p.db")).unwrap();
    l.save_state("w", &json!({"balances": {"USDT": 5.0}})).unwrap();
    let broken = || json!({"balances": {"USDT": f64::NAN}});      // becomes null in JSON — once saved, the next start could not read the wallet nor close what it holds
    assert!(l.save_state("w", &broken()).is_err());
    assert!(l.register_open("p", "e", "BTC", "directional", 10.0, "2024-01-01T00:00:03", "x", &json!({}), vec![("w", broken())], &[]).is_err());
    assert!(l.save_all(vec![("w", broken())], &[], None).is_err());
    assert_eq!((l.state("w").unwrap(), l.used("e", "").unwrap()), (Some(json!({"balances": {"USDT": 5.0}})), false), "the holding is not written either");
    l.save_all(vec![], &[("slot", json!({"last": null}))], None).unwrap();      // a null in a strategy slot is a value with a meaning
    std::fs::remove_dir_all(d).ok();
}

/// Liquidation (user decision 7, 12-27): the sum of the P&L in the ledger = the change of the money in the wallet. Funding only for the time it was held, the loss only up to the money in the wallet.
#[test]
fn a_liquidated_position_leaves_the_same_money_in_the_wallet_and_the_ledger() {
    use at_core::{fill::Level, guard::Side};
    let rules = || PerpRules { fee: 0.0004, liq_fee: Some(0.0125), ..Default::default() };
    let at = |px: f64| [Level { price: px, size: 1e9 }];
    const H: i64 = 3_600_000_000;
    // (price at the liquidation, funding rate — before, while and after holding): an ordinary one · a jump that turns equity negative · funding paid · funding received larger than the money short
    for (px, rate) in [(152.0, 0.0), (152.0, 0.01), (152.0, -0.002), (170.0, 0.0), (170.0, 0.01), (170.0, -0.05), (152.0, 0.05)] {
        let mut w = PerpWallet::new(100.0, rules(), 0.0, 0.0).hedge();
        let mut led = 0.0;
        for (pid, q) in [("a", 120.0), ("b", 70.0)] {
            let f = w.open_lev(pid, "XUSDT", Side::Short, q, 2, (&at(100.0), &at(100.0)), 100.0, 10 * H).unwrap();
            led -= f.fee;
        }
        let q = [w.pos("a").unwrap().clone(), w.pos("b").unwrap().clone()];
        let mut gone = w.check_liquidation(&[("XUSDT".to_string(), px)].into(), 15 * H);
        gone.sort();
        assert_eq!(gone, ["a", "b"], "{px}");
        let ev = [(9 * H / 1000, 0.5), (12 * H / 1000, rate), (17 * H / 1000, 0.5), (99 * H / 1000, 0.5)];      // 17:00 = after the liquidation (15:00), before the clearing up (20:00) — a settlement for a position that was gone
        for (pid, p) in ["a", "b"].iter().zip(&q) {
            let mut again = PerpWallet::new(0.0, rules(), 0.0, 0.0).hedge();      // the same after saving and starting again
            again.load(&w.to_json()).unwrap();
            w = again;
            assert_eq!((w.opened(pid), w.opened("c")), (Some(10 * H), None));
            let f = w.close(pid, (&at(px), &at(px)), px, &ev, 20 * H).unwrap();
            assert_eq!(f.until_us, 15 * H);
            led += (p.entry - f.price) * f.qty - f.fee + p.entry * p.qty * rate + f.waived;
            assert!(f.waived == 0.0 || px > 160.0 || rate < 0.0, "no loss was waived, yet {f:?}");
        }
        assert!(w.usdt() >= 0.0 && (w.usdt() - 100.0 - led).abs() < 1e-9, "price {px} rate {rate}: wallet {} · ledger {led}", w.usdt() - 100.0);
        if (px, rate) == (170.0, 0.01) { assert!(w.usdt().abs() < 1e-9, "funding received first fills the loss that was not borne: {}", w.usdt()) }
        if (px, rate) == (152.0, 0.01) { assert!(w.usdt() > 1.0, "funding received comes into the wallet: {}", w.usdt()) }
    }
}

/// An old liquidation record without its opening time (before 12-27) = unknown — taking it for 1970 would ask for the funding since then.
#[test]
fn an_old_liquidation_without_its_open_time_says_so() {
    let mut w = PerpWallet::new(0.0, PerpRules { fee: 0.0004, ..Default::default() }, 0.0, 0.0);
    w.load(&serde_json::json!({"balances": {"USDT": 5.0}, "short_positions": {}, "liquidated": {"a": {"symbol": "XUSDT", "price": 2.0, "fee": 0.1, "quantity": 1.0, "side": "short"}}})).unwrap();
    assert_eq!((w.opened("a"), w.liquidated_ids()), (None, vec!["a".to_string()]));
}

#[test]
fn a_file_that_cannot_use_wal_is_an_error() {
    assert!(Ledger::open(Path::new(":memory:"), Path::new(":memory:")).is_err_and(|e| e.contains("WAL")));
}

#[test]
fn a_wallet_field_of_the_wrong_kind_is_not_read_as_empty() {
    let mut w = PerpWallet::new(1.0, PerpRules::default(), 0.0, 0.0);
    let pos = |k: &str, v: Value| { let mut p = json!({"symbol": "BTCUSDT", "entry_price": 1.0, "quantity": 1.0, "margin_used": 1.0, "leverage": 1, "entry_fee": 0.1, "opened_at": "2026-12-26 00:00:00"}); p[k] = v; json!({"balances": {"USDT": 1.0}, "short_positions": {"p": p}}) };
    assert_eq!(w.load(&pos("entry_fee", json!(0.1))), Ok(()));
    for bad in [pos("leverage", json!("2")), pos("entry_fee", json!("0.1")), json!({"balances": {}, "short_positions": []}), json!({"balances": {}, "liquidated": "x"})] { assert!(w.load(&bad).is_err(), "{bad}") }
    assert_eq!((w.ids(), w.load(&json!({"balances": {"USDT": 1.0}}))), (vec!["p".to_string()], Ok(())), "unreadable: the previous wallet stays, and a wallet that never held anything is read");
    let mut s = SpotWallet::new(Default::default(), 0.0, 0.0, 0.0);
    assert!(s.load(&json!({"balances": {}, "pending_transfers": [1]})).is_err());
    assert_eq!(s.load(&json!({"balances": {}})), Ok(()));
}

#[test]
fn limits_block_what_they_cannot_read() {
    let d = dir("limits");
    let db = d.join("t.db");
    drop(Ledger::open(&db, &d.join("p.db")).unwrap());
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute_batch("CREATE TABLE risk_state (id INTEGER PRIMARY KEY, trading_state TEXT); INSERT INTO risk_state VALUES (1, 'ACTIVE')").unwrap();
    let ask = |n: usize| Limits::new(db.clone(), L0 { max_orders_per_minute: n, max_notional_per_coin_usd: 100.0 }).handle(r#"{"op": "reserve", "engine": "e", "coin": "BTC", "notional": 10.0, "now": 1798200000.0}"#);
    assert_eq!(ask(1)["ok"], true);
    c.execute("INSERT INTO open_positions VALUES ('p', 'e', 'ETH', 'x', 1.0, '9999-unknown time', '', '')", []).unwrap();
    assert_eq!(ask(1)["code"], "RATE_LIMIT_EXCEEDED", "an entry time that cannot be read still counts as one entry");
    assert_eq!(ask(2)["ok"], true);
    c.execute("UPDATE risk_state SET trading_state = 'halted!'", []).unwrap();
    assert_eq!(ask(2)["code"], "LEDGER_ERROR", "an unknown account state is not read as a normal one");
    c.execute("UPDATE risk_state SET trading_state = 'ACTIVE'", []).unwrap();
    c.execute("INSERT INTO strategy_state VALUES ('account_trading_state', '{\"x\":1}', '')", []).unwrap();
    assert_eq!(ask(2)["code"], "LEDGER_ERROR");
    let lim = L0 { max_orders_per_minute: 5, max_notional_per_coin_usd: 100.0 };
    assert_eq!((check_l0("ACTIVE", &mut vec![], &lim, 0.0, f64::NAN, 0.0), check_l0("ACTIVE", &mut vec![], &lim, f64::NAN, 1.0, 0.0)), (Some("SIZE_INVALID"), Some("SIZE_INVALID")), "an unknown size looks as if it passes no limit");
    std::fs::remove_dir_all(d).ok();
}

// ── Answers of exchanges and of the market data service ──

const X: &str = "OKX:ETHUSDT.PERP";
const U: &str = "UPBIT:KRW-XRP.SPOT";
const B: &str = "BINANCE:XRPUSDT.PERP";
type Get = fn(&str) -> Res<Value>;

#[test]
fn a_200_that_carries_an_error_or_nothing_is_an_error() {
    let refused: Get = |_| Ok(json!({"code": "50026", "msg": "System busy", "data": []}));
    for r in [direct::price(refused, X).map(|_| ()), direct::book(refused, X).map(|_| ()), direct::funding(refused, X, 0, 1).map(|_| ())] { assert!(r.as_ref().is_err_and(|e| e.contains("50026")), "{r:?}") }
    for empty in [(|_| Ok(json!([]))) as Get, |_| Ok(json!({"code": "0", "data": []})), |_| Ok(Value::Null), |_| Ok(json!("maintenance"))] {
        for id in [X, U, B] { assert!(direct::price(empty, id).is_err() && direct::book(empty, id).is_err(), "{id}: {:?}", empty("")) }
    }
}

#[test]
fn another_symbols_answer_is_not_used() {
    let other: Get = |u| Ok(if u.contains("okx") { json!({"code": "0", "data": [{"instId": "BTC-USDT-SWAP", "last": "9", "ctVal": "1", "asks": [["2", "1"]], "bids": [["1", "1"]]}]}) }
        else if u.contains("upbit") { json!([{"market": "KRW-BTC", "trade_price": 9.0, "orderbook_units": [{"ask_price": 2, "bid_price": 1, "ask_size": 1, "bid_size": 1}]}]) } else { json!({"symbol": "BTCUSDT", "price": "9"}) });
    for id in [X, U, B] { assert!(direct::price(other, id).is_err(), "{id}") }
    for id in [X, U] { assert!(direct::book(other, id).is_err(), "{id}") }
    let paid: Get = |u| { let r = json!([{"symbol": "BTCUSDT", "instId": "BTC-USDT-SWAP", "fundingTime": S.to_string(), "fundingRate": "0.0001", "realizedRate": "0.0001"}]); Ok(if u.contains("okx") { json!({"code": "0", "data": r}) } else { r }) };
    for id in [X, B] { assert!(direct::funding(paid, id, S, S + H).is_err(), "{id}: a settlement of another symbol") }
}

#[test]
fn an_impossible_book_or_rate_is_an_error() {
    let crossed: Get = |_| Ok(json!({"bids": [["2.1", "1"]], "asks": [["2.0", "1"]]}));
    assert!(direct::book(crossed, B).is_err(), "the bid is above the ask");
    let one: Get = |_| Ok(json!({"bids": [["2.1", "1"]], "asks": []}));
    assert!(direct::book(one, B).is_ok(), "the engine judges a one-sided book");
    let won: Get = |_| Ok(json!({"reutersCode": "FX_USDKRW", "closePrice": "1.39"}));
    assert!(direct::fx(won).is_err(), "an exchange rate in another unit");
}

const H: i64 = 3_600_000;
const S: i64 = 1_797_580_800_000;
#[test]
fn a_funding_answer_must_reach_the_end() {
    let none: Get = |u| Ok(if u.contains("okx") { json!({"code": "0", "data": []}) } else { json!([]) });
    for id in [X, B] {
        assert_eq!(direct::funding(none, id, S, S + 5 * H), Ok(vec![]), "a span that may have had no settlement");
        assert!(direct::funding(none, id, S, S + 10 * H).is_err(), "{id}: no settlement at all for ten hours");
    }
    let old: Get = |_| Ok(json!([{"symbol": "XRPUSDT", "fundingTime": S, "fundingRate": "0.0001"}]));
    assert!(direct::funding(old, B, S, S + 8 * H).is_ok_and(|v| v.len() == 1));
    assert!(direct::funding(old, B, S, S + 20 * H).is_err(), "the later settlements are missing");
    let odd: Get = |_| Ok(json!([{"symbol": "XRPUSDT", "fundingTime": S, "fundingRate": "1.5"}]));
    assert!(direct::funding(odd, B, S, S + H).is_err(), "150% at once");
}

/// The replay, like live, gives the whole history or an error — not silently just the first 1,000 rows.
#[test]
fn replay_funding_is_not_cut_at_a_thousand() {
    let mut cx = Ctx::bare(SpotWallet::new([].into(), 0.0, 0.0, 0.0), Risk::new(1.0, RiskLimits { max_orders_per_minute: 9, max_notional_per_coin_usd: 1.0, max_positions_per_strategy: 1 }));
    cx.funding.insert("XUSDT".into(), (1..=1001).map(|k| (k * H, 0.0001)).collect());
    cx.clock.set(1001.0 * 3600.0);
    assert_eq!(cx.funding_try("BINANCE:XUSDT.PERP", "XUSDT", 0, 1001 * H).map(|v| v.len()), Ok(1001));
}

/// A market data service that always sends the same body
fn md(body: &'static str) -> Quotes {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || for s in l.incoming() {
        let (mut s, mut b) = (s.unwrap(), [0u8; 4096]);
        s.read(&mut b).unwrap();
        s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes()).unwrap();
    });
    Quotes::new(&at)
}

#[test]
fn the_market_data_service_is_checked_too() {
    assert!(md(r#"{"bids": [[2.1, 1]], "asks": [[2.0, 1]]}"#).book(B).is_err(), "crossed book");
    assert!(md(r#"{"rate": 1.39, "source": "naver"}"#).fx().is_err() && md(r#"{"rate": 1390, "source": "naver"}"#).fx() == Ok(1390.0));
    assert!(md(r#"{"events": []}"#).funding(B, S, S + 30 * H).is_err());
    assert!(md(r#"{"events": [[1797580800000, 1.5]]}"#).funding(B, S, S + H).is_err());
    assert!(md(r#"{"events": [[5, 0.0001]]}"#).funding(B, S, S + H).is_err(), "a settlement outside the time asked for");
    assert_eq!(md(r#"{"events": [[1797580800000, 0.0001]]}"#).funding(B, S, S + H), Ok(vec![(S, 0.0001)]));
}

// ── Files ──

fn write(p: &Path, cols: Vec<(&str, ArrayRef)>) {
    let b = RecordBatch::try_from_iter_with_nullable(cols.into_iter().map(|(n, a)| (n, a, true))).unwrap();
    let mut w = parquet::arrow::ArrowWriter::try_new(std::fs::File::create(p).unwrap(), b.schema(), None).unwrap();
    w.write(&b).unwrap();
    w.close().unwrap();
}

#[test]
fn an_empty_cell_is_not_zero() {
    let d = dir("cells");
    let p = d.join("a.parquet");
    write(&p, vec![("timestamp", Arc::new(TimestampNanosecondArray::from(vec![Some(1), None]))), ("rate", Arc::new(Float64Array::from(vec![Some(0.1), None]))), ("volume", Arc::new(Int64Array::from(vec![Some(5), None])))]);
    assert!(read_cols(&p, &["timestamp"]).unwrap().remove(0).i().is_err(), "an empty time is not the year 1970");
    let v = read_cols(&p, &["volume"]).unwrap().remove(0).f().unwrap();
    assert!(v[0] == 5.0 && v[1].is_nan(), "{v:?}");
    let q = d.join("b.parquet");
    write(&q, vec![("timestamp", Arc::new(TimestampNanosecondArray::from(vec![1, 2]))), ("rate", Arc::new(Float64Array::from(vec![Some(0.1), None])))]);
    assert!(read_funding(&d.join("none"), &q).is_err_and(|e| e.contains("b.parquet")), "one empty rate among them makes every P&L NaN");
    std::fs::remove_dir_all(d).ok();
}

fn series(root: &Path, rows: usize, close: f64) {
    let d = root.join("binance/perp/BTC/1h");
    std::fs::create_dir_all(d.join("day")).unwrap();
    let f = |x: f64| -> ArrayRef { Arc::new(Float64Array::from(vec![1.0, x])) };
    let t: ArrayRef = Arc::new(Int64Array::from(vec![S, S + H]));
    write(&d.join("day/a.parquet"), vec![("open_time", t.clone()), ("ingested_at", t), ("open", f(1.0)), ("high", f(1.0)), ("low", f(1.0)), ("close", f(close)), ("base_vol", f(1.0))]);
    std::fs::write(d.join("manifest.json"), json!({"files": {"day/a.parquet": {"rows": rows}}}).to_string()).unwrap();
}

#[test]
fn stored_bars_are_counted_and_looked_at() {
    let d = dir("store");
    let open = || BarStore::open(&d, "binance", "perp", "BTC", "1h").map(|s| s.candles(i64::MAX / 2, 10).len());
    series(&d, 2, 1.0);
    assert_eq!(open(), Ok(2));
    series(&d, 3, 1.0);
    assert!(open().is_err_and(|e| e.contains("day/a.parquet")), "the list says 3 bars, the file has 2");
    series(&d, 1, 1.0);
    assert_eq!(open(), Ok(2), "the bar file is written first — more than listed is a bar that just came");
    for bad in [f64::NAN, 0.0, f64::INFINITY] { series(&d, 2, bad); assert!(open().is_err(), "close {bad}") }
    series(&d, 2, 1.0);
    std::fs::write(d.join("corrections.jsonl"), "{\"series\": \"okx/perp/ET").unwrap();
    assert_eq!(open(), Ok(2), "one line of another series cut off in writing does not stop every symbol");
    std::fs::write(d.join("corrections.jsonl"), "{\"series\": \"binance/perp/BTC/1h\"}\n").unwrap();
    assert!(open().is_err());
    std::fs::remove_dir_all(d).ok();
}

// ── The loop ──

/// An engine that decides on every 1-hour bar — the store has only the BTC bars, those of ETH never come.
struct Waits(Vec<Series>);
impl Engine for Waits {
    fn name(&self) -> &str { "w" }
    fn bar_seconds(&self) -> i64 { 3600 }
    fn on_bar_close(&mut self, _: &mut Ctx) -> Res<()> { Ok(()) }
    fn series(&self) -> Vec<Series> { self.0.clone() }
    fn guard_targets(&self) -> Vec<GuardTarget> { vec![] }
    fn guard_close(&mut self, _: &mut Ctx, _: &str, _: at_core::guard::Reason) -> Res<()> { Ok(()) }
    fn open_ids(&self) -> Vec<String> { vec![] }
    fn restore(&mut self, _: &[RestoredOpen]) -> Res<()> { Ok(()) }
    fn open_rows(&self) -> Vec<Value> { vec![] }
}

#[test]
fn a_bar_that_never_comes_is_told_once() {
    let d = dir("late");
    let mut cx = Ctx::bare(SpotWallet::new(Default::default(), 0.0, 0.0, 0.0), Risk::new(1000.0, RiskLimits { max_orders_per_minute: 30, max_notional_per_coin_usd: 2000.0, max_positions_per_strategy: 5 }));
    let t0 = S as f64 / 1000.0;
    cx.clock = SimClock::new(t0);
    cx.ledger = Some((Ledger::open(&d.join("trades.db"), &d.join("paper_state.db")).unwrap(), "w".into()));
    let one = |b: &str| Series { id: format!("BINANCE:{b}USDT.PERP"), venue: "binance".into(), market: "perp".into(), base: b.into(), tf: "1h".into() };
    let t: Vec<i64> = (-2..5).map(|i| S + i * H).collect();
    let f = vec![1.0; t.len()];
    cx.stores.insert((one("BTC").id, "1h".into()), BarStore::from_rows(H, &t, &t.iter().map(|x| x + H).collect::<Vec<_>>(), [&f, &f, &f, &f, &f]).unwrap());
    let cfg = Cfg { owner: "rust".into(), close_delay: 3.0, tick_s: 5.0, hb_s: 100.0, ttl_s: 300.0, poll_s: 1.0, mine: true, px_fail_s: 60.0, hold: None, window: (None, None), spec: None, fire_on_start: false, status: None, end: Some(t0 + 3.5 * 3600.0), cover: None };
    run(&mut Waits(vec![one("BTC"), one("ETH")]), &mut cx, Time::Sim(t0 + 100.0), &cfg, &stop::stop(), |_, _| Ok(())).unwrap();
    std::fs::remove_dir_all(&d).ok();
    let n: Vec<&String> = cx.notes.iter().map(|x| &x.1).collect();
    assert!(n.len() == 1 && n[0].contains("ETHUSDT") && !n[0].contains("BTCUSDT"), "only the symbols that did not come, and the same words once: {n:?}");
}
