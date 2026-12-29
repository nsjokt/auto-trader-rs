//! 시세 서비스가 끊기면 거래소에서 직접 받는다(M102.1 ①). 응답 모양 = 12-26 실제 응답을 줄인 것.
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
        _ => return Err(format!("모르는 주소 {url}")),
    })
}

/// 대답 하나를 되풀이하는 시세 서비스.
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
    assert!((okx.0[0].1 - 30.898).abs() < 1e-9 && (okx.1[0].1 - 320.663).abs() < 1e-9, "OKX 수량은 계약 × 0.1 ETH: {okx:?}");
    assert_eq!(lv(&q.book("UPBIT:KRW-XRP.SPOT").unwrap()), (vec![(1100.0, 6.5)], vec![(1101.0, 5.5)]));
    assert_eq!(q.funding("BINANCE:XRPUSDT.PERP", 1798160000000, 1798190000000), Ok(vec![(1798185600001, -0.0002)]));
    assert_eq!(q.funding("OKX:ETHUSDT.PERP", 0, 1798240000000), Ok(vec![(1798185600000, -0.000006), (1798214400000, 0.000015)]), "오래된 것부터");
    assert!(q.down_s() > 0.0, "끊긴 시간을 센다 — 오래되면 새 진입을 막는다");
}

#[test]
fn bad_answers_are_errors_and_without_the_switch_nothing_goes_out() {
    let q = Quotes::new("http://127.0.0.1:1").with_direct(fake);
    assert!(q.book("BINANCE:BADUSDT.PERP").is_err_and(|e| e.contains("모양 이상")), "순서가 어긋난 호가");
    assert!(q.price("BYBIT:ETHUSDT.PERP").is_err_and(|e| e.contains("길이 없는 종목")));
    assert!(q.funding("BINANCE:BTCUSDT.SPOT", 0, 1).is_err());
    assert!(direct::fx(|_| Ok(json!({"exchangeInfo": {"reutersCode": "FX_JPYKRW", "closePrice": "900"}}))).is_err());
    let off = Quotes::new("http://127.0.0.1:1");
    assert!(off.price("BINANCE:BTCUSDT.SPOT").is_err_and(|e| !e.contains("직접")));
}

/// 서비스가 거절한 종목(404)은 직접 묻지 않는다. 거래소 조회 실패(502)는 그 요청만 직접 — 서비스는 살아 있다. 끊긴 서비스는 30초에 한 번만 두드린다.
#[test]
fn a_living_service_stays_in_charge() {
    static A: AtomicU32 = AtomicU32::new(0);
    static B: AtomicU32 = AtomicU32::new(0);
    static C: AtomicU32 = AtomicU32::new(0);
    let q = Quotes::new(&md("404 Not Found", r#"{"error":"REJECTED"}"#, &A)).with_direct(fake);
    assert!(q.price("BINANCE:BTCUSDT.SPOT").is_err_and(|e| e.contains("REJECTED") && !e.contains("직접")) && q.down_s() == 0.0);
    let q = Quotes::new(&md("502 Bad Gateway", r#"{"error":"UPSTREAM"}"#, &B)).with_direct(fake);
    for _ in 0..2 { assert_eq!(q.price("BINANCE:BTCUSDT.SPOT"), Ok(49480.97)) }
    assert_eq!((q.down_s(), B.load(Ordering::SeqCst)), (0.0, 2));
    let q = Quotes::new(&md("이상한 줄", "", &C)).with_direct(fake);
    for _ in 0..3 { assert_eq!(q.price("BINANCE:BTCUSDT.SPOT"), Ok(49480.97)) }
    assert_eq!(C.load(Ordering::SeqCst), 1, "끊긴 서비스에 요청마다 매달리지 않는다");
}

/// 결정 32(12-27): 거래소가 막은 동안에는 보유 종목만 30초에 한 번 직접 묻는다.
#[test]
fn a_blocked_exchange_is_asked_only_for_what_is_held() {
    static A: AtomicU32 = AtomicU32::new(0);
    static N: AtomicU32 = AtomicU32::new(0);
    fn count(url: &str) -> Res<Value> { N.fetch_add(1, Ordering::SeqCst); if url.ends_with("fapi/v1/ticker/price?symbol=XRPUSDT") { Ok(json!({"symbol": "XRPUSDT", "price": "0.5"})) } else { fake(url) } }
    let hold = |q: &Quotes| { q.held.borrow_mut().insert("BINANCE:XRPUSDT.PERP".into()); };
    for why in ["binance 쉬는 중(41초 남음): HTTP 429 {}", "HTTP 418 {}", r#"HTTP 200 {\"code\":\"50011\"}"#] {
        N.store(0, Ordering::SeqCst);
        let body: &'static str = Box::leak(format!(r#"{{"error":"UPSTREAM","reason":"{why}"}}"#).into_boxed_str());
        let mut q = Quotes::new(&md("502 Bad Gateway", body, &A)).with_direct(count);
        assert!(q.price("BINANCE:BTCUSDT.SPOT").is_err_and(|e| e.contains("보유하지 않은")) && N.load(Ordering::SeqCst) == 0, "{why}");
        hold(&q);
        assert!(q.book("BINANCE:XRPUSDT.PERP").is_ok());
        assert!(q.book("BINANCE:XRPUSDT.PERP").is_ok(), "같은 바퀴의 둘째 물음은 그 답을 받는다");
        assert_eq!(N.load(Ordering::SeqCst), 1, "{why}");
        assert!(q.funding("BINANCE:XRPUSDT.PERP", 1798160000000, 1798190000000).is_ok(), "묻는 것마다 따로 센다");
        let n = N.load(Ordering::SeqCst);
        assert!(q.funding("BINANCE:XRPUSDT.PERP", 1798150000000, 1798190000000).is_ok() && N.load(Ordering::SeqCst) == n + 1, "다른 구간은 다른 물음이다 — 앞 구간의 답을 주면 정산이 빠진다");
        assert!(q.fx().is_ok(), "환율은 보유를 닫는 데 필요하다");
        let (n, next) = (N.load(Ordering::SeqCst), |q: &Quotes| q.round(["BINANCE:XRPUSDT.PERP".to_string()].into_iter(), false));
        assert!(!next(&q), "30초 안에는 바퀴를 돌지 않는다");
        assert!(q.book("BINANCE:XRPUSDT.PERP").is_err_and(|e| e.contains("30초에 한 번")) && q.price("BINANCE:XRPUSDT.PERP").is_err() && q.fx().is_ok(), "쉬는 바퀴에는 아무것도 안 묻는다. 5분 쓰는 환율은 그대로");
        assert_eq!(N.load(Ordering::SeqCst), n, "{why}");
        assert!(q.round(["BINANCE:XRPUSDT.PERP".to_string()].into_iter(), true) && q.price("BINANCE:XRPUSDT.PERP").is_ok() && q.book("BINANCE:XRPUSDT.PERP").is_ok(), "봉 판단은 간격과 상관없이 다 묻는다");
        assert!(!next(&q) && N.load(Ordering::SeqCst) == n + 2, "그 바퀴 뒤로 다시 30초");
        q.gap = std::time::Duration::ZERO;
        assert!(next(&q) && q.book("BINANCE:XRPUSDT.PERP").is_ok() && N.load(Ordering::SeqCst) == n + 3, "간격이 지나면 다시");
    }
    // 시세 서비스가 죽어 직접 묻다가 막혀도 같다. 다른 거래소는 그대로
    static M: AtomicU32 = AtomicU32::new(0);
    fn ban(url: &str) -> Res<Value> { M.fetch_add(1, Ordering::SeqCst); if url.contains("binance") { Err(format!("{url}: curl: (22) The requested URL returned error: 429")) } else { fake(url) } }
    let q = Quotes::new("http://127.0.0.1:1").with_direct(ban);
    for _ in 0..3 { assert!(q.price("BINANCE:BTCUSDT.SPOT").is_err()) }
    assert_eq!(M.load(Ordering::SeqCst), 1, "막은 거래소에 되풀이해 묻지 않는다");
    assert_eq!(q.price("OKX:ETHUSDT.PERP"), Ok(1576.97));
}
