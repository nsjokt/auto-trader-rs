//! The rule while an exchange blocks us with "stop asking" (user decision 12-27): time to ask = time to decide.
//! Whenever an engine is called it may fetch whatever it needs. In between (30 seconds) the engine is not called. Instead of one test per rare check of each engine, the rule is seen through the real watch loop (reviews 12 to 15 found four different values out of step).
mod common;
use at_runtime::ledger::Ledger;
use at_runtime::live::{run, Cfg, Time};
use at_runtime::quotes::Quotes;
use at_runtime::replay::{Ctx, Engine, GuardTarget, Live, Series};
use at_runtime::risk::{RestoredOpen, Risk, RiskLimits, L0};
use at_runtime::wallet::SpotWallet;
use at_core::guard::Reason;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

type Res<T> = Result<T, String>;
const PERP: &str = "BINANCE:XRPUSDT.PERP";
const T: f64 = 1_798_027_200.0 - 20.0;      // 20 seconds before an hourly bar closes

/// Market data service: alive, but "resting" for everything
fn resting() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || for s in l.incoming() {
        let (mut s, mut b) = (s.unwrap(), [0u8; 4096]);
        s.read(&mut b).unwrap();
        let body = r#"{"error":"UPSTREAM","reason":"binance resting (41 s left): HTTP 429 {}"}"#;
        s.write_all(format!("HTTP/1.1 502 Bad Gateway\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes()).unwrap();
    });
    at
}
fn exch(url: &str) -> Res<Value> {
    Ok(match () {
        _ if url.contains("ticker/price?symbol=XRPUSDT") => json!({"symbol": "XRPUSDT", "price": "0.5"}),
        _ if url.contains("depth?symbol=XRPUSDT") => json!({"bids": [["0.49995", "1000"]], "asks": [["0.50005", "1000"]]}),
        _ if url.contains("fundingRate?symbol=XRPUSDT") => json!([]),
        _ if url.contains("FX_USDKRW") => json!({"exchangeInfo": {"reutersCode": "FX_USDKRW", "closePrice": "1,400.00"}}),
        _ => return Err(format!("unknown address {url}")),
    })
}
/// On every call asks for price, book, two funding ranges and the exchange rate, and notes what was empty.
#[derive(Default)]
struct Asker { seen: Vec<(&'static str, f64, Vec<&'static str>)> }
impl Asker {
    fn look(&mut self, cx: &Ctx, at: &'static str) {
        let (now, ms) = (cx.clock.time(), (cx.clock.time() * 1000.0) as i64);
        let got = [("price", cx.price(PERP, "XRPUSDT").is_ok()), ("order book", matches!(cx.try_book(PERP, "XRPUSDT"), Ok(Some(_)))), ("funding", cx.funding_try(PERP, "XRPUSDT", ms - 3_600_000, ms).is_ok()),
                   ("funding of another span", cx.funding_try(PERP, "XRPUSDT", ms - 7_200_000, ms).is_ok()), ("exchange rate", cx.fx().is_ok())];
        self.seen.push((at, now, got.into_iter().filter(|g| !g.1).map(|g| g.0).collect()));
    }
}
impl Engine for Asker {
    fn name(&self) -> &str { "asker" }
    fn bar_seconds(&self) -> i64 { 3600 }
    fn on_bar_close(&mut self, cx: &mut Ctx) -> Res<()> { self.look(cx, "bars"); Ok(()) }
    fn on_tick(&mut self, cx: &mut Ctx) -> Res<()> { self.look(cx, "tick"); Ok(()) }
    fn margin(&mut self, cx: &mut Ctx) -> Res<Option<Value>> { self.look(cx, "margin"); Ok(None) }
    fn series(&self) -> Vec<Series> { vec![] }
    fn probe(&self, _: &[String]) -> Vec<Series> { vec![Series { id: PERP.into(), venue: "binance".into(), market: "perp".into(), base: "XRP".into(), tf: "1h".into() }] }
    fn guard_targets(&self) -> Vec<GuardTarget> { vec![] }
    fn guard_close(&mut self, _: &mut Ctx, _: &str, _: Reason) -> Res<()> { Ok(()) }
    fn held(&self) -> Vec<(String, String)> { vec![(PERP.into(), "XRPUSDT".into())] }
    fn open_ids(&self) -> Vec<String> { vec!["p1".into()] }
    fn restore(&mut self, _: &[RestoredOpen]) -> Res<()> { Ok(()) }
    fn open_rows(&self) -> Vec<Value> { vec![] }
}
/// Ledger folder with one holding, and a ctx that sees a blocked exchange (gap = time between questions)
fn made(tag: &str, gap: Duration) -> (std::path::PathBuf, Ctx) {
    let dir = std::env::temp_dir().join(format!("blocked_{tag}_{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let mut cx = Ctx::bare(SpotWallet::new([].into(), 0.0, 0.0, 0.0), Risk::new(500.0, RiskLimits { max_orders_per_minute: 30, max_notional_per_coin_usd: 2000.0, max_positions_per_strategy: 5 }));
    cx.ledger = Some((Ledger::open(&dir.join("t.db"), &dir.join("p.db")).unwrap(), "w".into()));
    cx.clock.set(T);
    cx.register_open("p1", "asker", "XRP", 100.0, "breakout", &json!({})).unwrap();
    let mut q = Quotes::new(&resting()).with_direct(exch);
    q.gap = gap;
    let lim = at_runtime::limits::Limits::new(dir.join("t.db"), L0 { max_orders_per_minute: 30, max_notional_per_coin_usd: 2000.0 });
    cx.live = Some(Live { quotes: Some(q), store: None, limits: std::sync::Arc::new(std::sync::Mutex::new(lim)), lease: None, lost: Default::default() });
    (dir, cx)
}
/// 40 seconds of a watch loop started while blocked (eight ticks + one bar close). On a virtual clock, so no real time passes: gap 0 = always runs, one hour = rests all the way after what it asked while taking the seat.
fn go(tag: &str, gap: Duration) -> Vec<(&'static str, f64, Vec<&'static str>)> {
    let (dir, mut cx) = made(tag, gap);
    let cfg = Cfg { owner: "rust".into(), close_delay: 3.0, tick_s: 5.0, hb_s: 10.0, ttl_s: 30.0, poll_s: 1.0, mine: true, cover: None, px_fail_s: 600.0, hold: None, window: (None, None), spec: None, fire_on_start: false, status: None, end: Some(T + 40.0) };
    let mut e = Asker::default();
    run(&mut e, &mut cx, Time::Sim(T), &cfg, &common::stop(), |_, _| Ok(())).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    e.seen
}
#[test]
fn whenever_the_engine_is_called_it_gets_everything_it_asks_for() {
    for (tag, gap) in [("every", Duration::ZERO), ("rest", Duration::from_secs(3600))] {
        let l = go(tag, gap);
        assert!(l.iter().all(|x| x.2.is_empty()), "{tag}: asked for but not received {:?}", l.iter().filter(|x| !x.2.is_empty()).collect::<Vec<_>>());
        assert_eq!(l.iter().filter(|x| x.0 == "bars").count(), 1, "{tag}: the bar decision runs once even while resting — {l:?}");
        let ticks = l.iter().filter(|x| x.0 != "bars").count();
        if tag == "rest" { assert_eq!(ticks, 0, "the watch ran while resting: {l:?}") } else { assert!(ticks >= 8, "the watch does not run: {l:?}") }
    }
}
/// The trading program starts while the second program holds the seat and the exchange blocks: once it said 'starting' (= give it back), it takes the returned seat even in a resting round (review 16 — if it does not, the second one holds on for another 10 minutes).
#[test]
fn a_seat_asked_for_while_blocked_is_taken_even_in_a_resting_round() {
    let (dir, mut cx) = made("seat", Duration::from_secs(3600));
    let open = || Ledger::open(&dir.join("t.db"), &dir.join("p.db")).unwrap();
    assert!(open().lease_acquire("asker", "rust2", at_runtime::ledger::now_s() + 1000.0, 30.0).unwrap());
    let stop = common::stop();
    let cfg = Cfg { owner: "rust".into(), close_delay: 3.0, tick_s: 5.0, hb_s: 10.0, ttl_s: 30.0, poll_s: 0.05, mine: true, cover: None, px_fail_s: 600.0, hold: None, window: (None, None), spec: None, fire_on_start: false, status: Some(dir.join("s.json")), end: None };
    let within = |f: &dyn Fn() -> bool| { let t = Instant::now(); while !f() && t.elapsed() < Duration::from_secs(10) { std::thread::sleep(Duration::from_millis(20)) } f() };
    let (asked, took) = std::thread::scope(|sc| {
        let h = sc.spawn(|| {
            let l = open();
            let asked = within(&|| std::fs::read_to_string(dir.join("s.want.json")).is_ok_and(|t| t.contains("starting")));
            l.lease_release("asker", "rust2").unwrap();
            let took = within(&|| l.lease_row("asker").unwrap().is_some_and(|r| r.0 == "rust"));
            stop.store(true, Ordering::SeqCst);
            (asked, took)
        });
        run(&mut Asker::default(), &mut cx, Time::Wall, &cfg, &stop, |_, _| Ok(())).unwrap();
        h.join().unwrap()
    });
    assert!(asked, "did not ask for the seat back");
    assert!(took, "could not take the returned seat");
    std::fs::remove_dir_all(&dir).ok();
}
