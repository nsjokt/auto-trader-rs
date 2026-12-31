//! When the market data service is cut off, values come straight from the exchange (M102.1 ①). Shape of the answers = real ones of 12-26, cut down.
use at_runtime::direct::{self, Res};
use at_runtime::quotes::Quotes;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU32, Ordering};

fn fake(url: &str) -> Res<Value> {
    let has = |x: &str| url.contains(x);
    Ok(match () {
        _ if has("fapi/v1/depth?symbol=XRPUSDT") => json!({"bids": [["0.8147", "64146.0"], ["0.8146", "106906.4"]], "asks": [["0.8148", "39520.7"], ["0.8149", "1"]]}),
        _ if has("fapi/v1/depth?symbol=BADUSDT") => json!({"bids": [["1", "1"], ["2", "1"]], "asks": []}),
        _ if has("api/v3/ticker/price?symbol=BTCUSDT") => json!({"symbol": "BTCUSDT", "price": "49480.97000000"}),
        _ if has("fapi/v1/fundingRate?symbol=XRPUSDT") => json!([{"symbol": "XRPUSDT", "fundingTime": 1798156800001i64, "fundingRate": "0.0001"}, {"symbol": "XRPUSDT", "fundingTime": 1798185600001i64, "fundingRate": "-0.0002"}]),
        _ if has("instruments?instType=SWAP&instId=ETH-USDT-SWAP") => json!({"code": "0", "data": [{"instId": "ETH-USDT-SWAP", "ctVal": "0.1"}]}),
        _ if has("market/books?instId=ETH-USDT-SWAP") => json!({"code": "0", "data": [{"asks": [["1576.98", "3206.63", "0", "44"]], "bids": [["1576.97", "308.98", "0", "22"]]}]}),
        _ if has("market/ticker?instId=ETH-USDT-SWAP") => json!({"code": "0", "data": [{"instId": "ETH-USDT-SWAP", "last": "1576.97"}]}),
        _ if has("funding-rate-history?instId=ETH-USDT-SWAP") => json!({"code": "0", "data": [{"instId": "ETH-USDT-SWAP", "fundingTime": "1798214400000", "fundingRate": "0.000015"}, {"instId": "ETH-USDT-SWAP", "fundingTime": "1798185600000", "fundingRate": "-0.000006"}]}),
        _ if has("upbit.com/v1/orderbook?markets=KRW-XRP") => json!([{"market": "KRW-XRP", "orderbook_units": [{"ask_price": 1101, "bid_price": 1100, "ask_size": 5.5, "bid_size": 6.5}]}]),
        _ if has("upbit.com/v1/ticker?markets=KRW-XRP") => json!([{"market": "KRW-XRP", "trade_price": 1101.0}]),
        _ if has("FX_USDKRW") => json!({"exchangeInfo": {"reutersCode": "FX_USDKRW", "closePrice": "1,339.50"}}),
        _ => return Err(format!("unknown address {url}")),
    })
}

/// A market data service that repeats one answer.
fn md(code: &'static str, body: &'static str, hits: &'static AtomicU32) -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || for s in l.incoming() {
        let (mut s, mut b) = (s.unwrap(), [0u8; 4096]);
        let _ = s.read(&mut b);
        hits.fetch_add(1, Ordering::SeqCst);
        let _ = s.write_all(format!("HTTP/1.1 {code}\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes());
    });
    at
}

#[test]
fn a_dead_service_is_replaced_by_the_exchange() {
    let q = Quotes::new("http://127.0.0.1:1").with_direct(fake);
    assert_eq!(q.down_s(), 0.0);
    assert_eq!(q.price("BINANCE:BTCUSDT.SPOT"), Ok(49480.97));
    assert_eq!((q.price("OKX:ETHUSDT.PERP"), q.price("UPBIT:KRW-XRP.SPOT"), q.fx()), (Ok(1576.97), Ok(1101.0), Ok(1339.5)));
    let lv = |b: &(Vec<at_core::fill::Level>, Vec<at_core::fill::Level>)| (b.0.iter().map(|l| (l.price, l.size)).collect::<Vec<_>>(), b.1.iter().map(|l| (l.price, l.size)).collect::<Vec<_>>());
    assert_eq!(lv(&q.book("BINANCE:XRPUSDT.PERP").unwrap()), (vec![(0.8147, 64146.0), (0.8146, 106906.4)], vec![(0.8148, 39520.7), (0.8149, 1.0)]));
    let okx = lv(&q.book("OKX:ETHUSDT.PERP").unwrap());
    assert!((okx.0[0].1 - 30.898).abs() < 1e-9 && (okx.1[0].1 - 320.663).abs() < 1e-9, "an OKX quantity is contracts × 0.1 ETH: {okx:?}");
    assert_eq!(lv(&q.book("UPBIT:KRW-XRP.SPOT").unwrap()), (vec![(1100.0, 6.5)], vec![(1101.0, 5.5)]));
    assert_eq!(q.funding("BINANCE:XRPUSDT.PERP", 1798160000000, 1798190000000), Ok(vec![(1798185600001, -0.0002)]));
    assert_eq!(q.funding("OKX:ETHUSDT.PERP", 0, 1798240000000), Ok(vec![(1798185600000, -0.000006), (1798214400000, 0.000015)]), "oldest first");
    assert!(q.down_s() > 0.0, "it counts the time cut off — when it gets long, new entries are blocked");
}

#[test]
fn bad_answers_are_errors_and_without_the_switch_nothing_goes_out() {
    let q = Quotes::new("http://127.0.0.1:1").with_direct(fake);
    assert!(q.book("BINANCE:BADUSDT.PERP").is_err_and(|e| e.contains("odd order book shape")), "a book out of order");
    assert!(q.price("BYBIT:ETHUSDT.PERP").is_err_and(|e| e.contains("no way to ask for this symbol")));
    assert!(q.funding("BINANCE:BTCUSDT.SPOT", 0, 1).is_err());
    assert!(direct::fx(|_| Ok(json!({"exchangeInfo": {"reutersCode": "FX_JPYKRW", "closePrice": "900"}}))).is_err());
    let off = Quotes::new("http://127.0.0.1:1");
    assert!(off.price("BINANCE:BTCUSDT.SPOT").is_err_and(|e| !e.contains("direct")));
}

/// A symbol the service refuses (404) is not asked for directly. When the exchange lookup failed (502), only that request goes directly — the service is alive. A service that is cut off is knocked at only once in 30 seconds.
#[test]
fn a_living_service_stays_in_charge() {
    static A: AtomicU32 = AtomicU32::new(0);
    static B: AtomicU32 = AtomicU32::new(0);
    static C: AtomicU32 = AtomicU32::new(0);
    let q = Quotes::new(&md("404 Not Found", r#"{"error":"REJECTED"}"#, &A)).with_direct(fake);
    assert!(q.price("BINANCE:BTCUSDT.SPOT").is_err_and(|e| e.contains("REJECTED") && !e.contains("direct")) && q.down_s() == 0.0);
    let q = Quotes::new(&md("502 Bad Gateway", r#"{"error":"UPSTREAM"}"#, &B)).with_direct(fake);
    for _ in 0..2 { assert_eq!(q.price("BINANCE:BTCUSDT.SPOT"), Ok(49480.97)) }
    assert_eq!((q.down_s(), B.load(Ordering::SeqCst)), (0.0, 2));
    let q = Quotes::new(&md("an odd line", "", &C)).with_direct(fake);
    for _ in 0..3 { assert_eq!(q.price("BINANCE:BTCUSDT.SPOT"), Ok(49480.97)) }
    assert_eq!(C.load(Ordering::SeqCst), 1, "it does not hang on a dead service at every question");
}

/// Decision 32 (12-27): while the exchange blocks us, only what is held is asked for directly, once in 30 seconds.
#[test]
fn a_blocked_exchange_is_asked_only_for_what_is_held() {
    static A: AtomicU32 = AtomicU32::new(0);
    static N: AtomicU32 = AtomicU32::new(0);
    fn count(url: &str) -> Res<Value> { N.fetch_add(1, Ordering::SeqCst); if url.ends_with("fapi/v1/ticker/price?symbol=XRPUSDT") { Ok(json!({"symbol": "XRPUSDT", "price": "0.5"})) } else { fake(url) } }
    let hold = |q: &Quotes| { q.held.borrow_mut().insert("BINANCE:XRPUSDT.PERP".into()); };
    // the door of the market data service still speaks Korean; the words alone are enough
    for why in ["binance resting (41 s left): x", "binance 쉬는 중(41초 남음): x", "HTTP 429 {}", "HTTP 418 {}", r#"HTTP 200 {\"code\":\"50011\"}"#] {
        N.store(0, Ordering::SeqCst);
        let body: &'static str = Box::leak(format!(r#"{{"error":"UPSTREAM","reason":"{why}"}}"#).into_boxed_str());
        let mut q = Quotes::new(&md("502 Bad Gateway", body, &A)).with_direct(count);
        assert!(q.price("BINANCE:BTCUSDT.SPOT").is_err_and(|e| e.contains("that are not held")) && N.load(Ordering::SeqCst) == 0, "{why}");
        hold(&q);
        assert!(q.book("BINANCE:XRPUSDT.PERP").is_ok());
        assert!(q.book("BINANCE:XRPUSDT.PERP").is_ok(), "the second question of the same round gets that answer");
        assert_eq!(N.load(Ordering::SeqCst), 1, "{why}");
        assert!(q.funding("BINANCE:XRPUSDT.PERP", 1798160000000, 1798190000000).is_ok(), "each question is counted on its own");
        let n = N.load(Ordering::SeqCst);
        assert!(q.funding("BINANCE:XRPUSDT.PERP", 1798150000000, 1798190000000).is_ok() && N.load(Ordering::SeqCst) == n + 1, "another span is another question — the answer of the previous span would leave settlements out");
        assert!(q.fx().is_ok(), "the exchange rate is needed to close a holding");
        let (n, next) = (N.load(Ordering::SeqCst), |q: &Quotes| q.round(["BINANCE:XRPUSDT.PERP".to_string()].into_iter(), false));
        assert!(!next(&q), "no round within 30 s");
        assert!(q.book("BINANCE:XRPUSDT.PERP").is_err_and(|e| e.contains("once every 30 s")) && q.price("BINANCE:XRPUSDT.PERP").is_err() && q.fx().is_ok(), "nothing is asked in a resting round. The exchange rate, good for 5 minutes, stays");
        assert_eq!(N.load(Ordering::SeqCst), n, "{why}");
        assert!(q.round(["BINANCE:XRPUSDT.PERP".to_string()].into_iter(), true) && q.price("BINANCE:XRPUSDT.PERP").is_ok() && q.book("BINANCE:XRPUSDT.PERP").is_ok(), "a bar decision asks for everything whatever the interval");
        assert!(!next(&q) && N.load(Ordering::SeqCst) == n + 2, "30 s again from that round");
        q.gap = std::time::Duration::ZERO;
        assert!(next(&q) && q.book("BINANCE:XRPUSDT.PERP").is_ok() && N.load(Ordering::SeqCst) == n + 3, "again once the interval has passed");
    }
    // the same when the market data service is dead and asking directly gets blocked. Other exchanges are not affected
    static M: AtomicU32 = AtomicU32::new(0);
    fn ban(url: &str) -> Res<Value> { M.fetch_add(1, Ordering::SeqCst); if url.contains("binance") { Err(format!("{url}: curl: (22) The requested URL returned error: 429")) } else { fake(url) } }
    let q = Quotes::new("http://127.0.0.1:1").with_direct(ban);
    for _ in 0..3 { assert!(q.price("BINANCE:BTCUSDT.SPOT").is_err()) }
    assert_eq!(M.load(Ordering::SeqCst), 1, "an exchange that blocks us is not asked again and again");
    assert_eq!(q.price("OKX:ETHUSDT.PERP"), Ok(1576.97));
}
