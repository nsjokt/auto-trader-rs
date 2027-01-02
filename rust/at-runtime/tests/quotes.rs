//! Prices and order books from the market data service (quotes.rs): an answer that is odd, cut off or refused is an error, never a value.
//! (Until 2026-12-26 Python tests asked this; found missing in the check of 2027-01-02.)
use at_runtime::quotes::Quotes;
use std::io::{Read, Write};

const I: &str = "BINANCE:BTCUSDT.SPOT";
/// A service that gives one answer and is gone. cut = bytes missing at the end.
fn service(code: u16, body: &str, cut: usize) -> (Quotes, std::thread::JoinHandle<String>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (at, text) = (l.local_addr().unwrap(), format!("HTTP/1.1 {code} X\r\nContent-Length: {}\r\n\r\n{}", body.len(), &body[..body.len() - cut]));
    let t = std::thread::spawn(move || {
        let (mut s, mut b, mut n) = (l.accept().unwrap().0, [0u8; 4096], 0);
        while !b[..n].ends_with(b"\r\n\r\n") { n += s.read(&mut b[n..]).unwrap() }
        s.write_all(text.as_bytes()).unwrap();
        String::from_utf8_lossy(&b[..n]).lines().next().unwrap().to_string()
    });
    (Quotes::new(&format!("http://{at}/")), t)
}
fn refused<T: std::fmt::Debug>(code: u16, body: &str, cut: usize, why: &str, ask: impl Fn(&Quotes) -> Result<T, String>) {
    let (q, t) = service(code, body, cut);
    let r = ask(&q);
    t.join().unwrap();
    assert!(r.as_ref().is_err_and(|e| e.contains(why)), "{code} {body}: {r:?}");
}

#[test]
fn a_price_is_a_number_above_zero_from_an_answer_that_is_whole() {
    let (q, t) = service(200, r#"{"px": 100.25}"#, 0);
    assert_eq!((q.price(I), t.join().unwrap()), (Ok(100.25), format!("GET /price?inst_id={I} HTTP/1.1")));
    for (code, body, cut, why) in [(200, r#"{"px": 0}"#, 0, "odd price"), (200, r#"{"px": -1}"#, 0, "odd price"), (200, r#"{"px": null}"#, 0, "odd price"), (200, "{}", 0, "odd price"), (502, r#"{"px": 100.25}"#, 0, ": 502 "), (404, r#"{"px": 100.25}"#, 0, ": 404 "),
        (200, r#"{"px": 100.25}"#, 5, "broke off"), (200, "px", 0, "/price")] { refused(code, body, cut, why, |q| q.price(I)) }
    assert!(Quotes::new("http://127.0.0.1:1").price(I).unwrap_err().contains("market data service"), "nobody there");
}
#[test]
fn a_book_is_in_order_and_an_empty_side_stays_empty() {
    let (q, t) = service(200, r#"{"bids": [[99.5, 1.0], [99.0, 2.0]], "asks": [[100.5, 1.5]]}"#, 0);
    let (bids, asks) = q.book(I).unwrap();
    t.join().unwrap();
    assert_eq!((bids.len(), asks.len()), (2, 1));
    let (q, t) = service(200, r#"{"bids": [], "asks": []}"#, 0);
    assert!(q.book(I).is_ok_and(|b| b.0.is_empty() && b.1.is_empty()));
    t.join().unwrap();
    for body in [r#"{"bids": [[0, 1]], "asks": []}"#, r#"{"bids": [[99, 1], [99.5, 1]], "asks": []}"#, r#"{"bids": [], "asks": [[101, 1], [100, 1]]}"#, r#"{"error": "x"}"#] { refused(200, body, 0, "odd order book", |q| q.book(I)) }
}
#[test]
fn the_exchange_rate_is_none_when_every_source_failed() {
    let (q, t) = service(200, r#"{"rate": 1387.5, "source": "naver"}"#, 0);
    assert_eq!(q.fx(), Ok(1387.5));
    t.join().unwrap();
    refused(200, r#"{"rate": 1400.0, "source": "constant"}"#, 0, "every exchange-rate source failed", |q| q.fx());
    for body in [r#"{"rate": 0, "source": "naver"}"#, r#"{"rate": null, "source": "naver"}"#] { refused(200, body, 0, "odd exchange rate", |q| q.fx()) }
}
#[test]
fn funding_is_in_order_and_inside_the_span_asked_for() {
    let p = "BINANCE:BTCUSDT.PERP";
    for (body, want) in [(r#"{"events": [[1, 0.1], [2, -0.2]]}"#, vec![(1, 0.1), (2, -0.2)]), (r#"{"events": []}"#, vec![])] {
        let (q, t) = service(200, body, 0);
        assert_eq!(q.funding(p, 1, 9), Ok(want));
        t.join().unwrap();
    }
    for body in [r#"{"events": [[2, 0.1], [1, 0.1]]}"#, r#"{"events": [[1, 0.1], [1, 0.1]]}"#, r#"{"events": [[1, "x"]]}"#, "{}",
        r#"{"events": [[0, 0.1]]}"#, r#"{"events": [[1, 0.1], [10, 0.1]]}"#] { refused(200, body, 0, p, |q| q.funding(p, 1, 9)) }
    refused(502, r#"{"events": []}"#, 0, ": 502 ", |q| q.funding(p, 1, 9));
}
