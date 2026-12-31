//! Price alerts — only those that arrived are marked as rung, and no new symbol gets registered at the quote service.
use at_jobs::pricealert::{num_text, run};
use at_jobs::Res;
use serde_json::{json, Value};
use std::cell::RefCell;

const NOW: f64 = 1_798_243_200.0;

#[test]
fn numbers_read_well() {
    assert_eq!([143_251_000.0, 0.00001234, 1234.5678901234, 100.0, 999.5].map(num_text), ["143,251,000", "0.00001234", "1,234.56789", "100", "999.5"]);
}

#[test]
fn fires_once_and_only_marks_what_was_delivered() {
    let d = std::env::temp_dir().join(format!("at_pricealert_{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("price_alerts.json");
    let a = |id: &str, coin: &str, ex: &str, dir: &str, price: f64| json!({"id": id, "coin": coin, "exchange": ex, "price": price, "dir": dir, "note": if id == "1" { "a note" } else { "" }, "created": 1.5, "triggered": false});
    let read = || serde_json::from_slice::<Vec<Value>>(&std::fs::read(&p).unwrap()).unwrap();
    let asked = RefCell::new(vec![]);
    let px = |coin: &str, x: f64, age: f64| (format!("BINANCE:{coin}USDT.SPOT"), json!({"px": x, "recv": (NOW - age) * 1000.0}));
    let get = |u: &str| -> Res<(u16, String)> {
        asked.borrow_mut().push(u.to_string());
        Ok((200, match u {
            "http://md/prices" => json!({"prices": serde_json::Map::from_iter([px("BTC", 100.0, 5.0), px("ETH", 50.0, 61.0)])}),
            "https://api.binance.com/api/v3/ticker/price?symbol=ETHUSDT" => json!({"price": "51.0"}),
            "https://api.upbit.com/v1/ticker?markets=KRW-XRP" => json!([{"trade_price": 3000.0}]),
            "https://www.okx.com/api/v5/market/ticker?instId=SOL-USDT" => json!({"data": [{"last": "200"}]}),
            _ => return Ok((400, "none".into())),
        }.to_string()))
    };
    let start = json!([a("1", "BTC", "binance", "above", 100.0), a("2", "BTC", "binance", "below", 99.9), a("3", "ETH", "binance", "above", 50.5), a("4", "XRP", "upbit", "below", 3000.0), a("5", "SOL", "okx", "above", 201.0), a("6", "BTC", "binance", "above", 90.0), json!({"id": "7", "coin": "BTC", "exchange": "binance", "price": 1.0, "dir": "above", "triggered": true})]);
    std::fs::write(&p, start.to_string()).unwrap();
    let said = RefCell::new(vec![]);
    let e = run(&p, "http://md", NOW, &get, &|t| { said.borrow_mut().push(t.to_string()); !t.contains("XRP") }).unwrap_err();
    assert_eq!(*said.borrow(), ["🔔 Price alert: BTC/binance ▲ up through 100 (now 100) — a note", "🔔 Price alert: ETH/binance ▲ up through 50.5 (now 51)", "🔔 Price alert: XRP/upbit ▼ down through 3,000 (now 3,000)", "🔔 Price alert: BTC/binance ▲ up through 90 (now 100)"]);
    assert!(e.contains("XRP/upbit the alert could not be sent") && e.contains("3 rang"), "{e}");
    assert_eq!(asked.borrow().iter().filter(|u| u.starts_with("http://md")).collect::<Vec<_>>(), ["http://md/prices"]);      // it does not ask through /price
    let got = read();
    assert_eq!(got.iter().map(|x| x["triggered"] == true).collect::<Vec<_>>(), [true, false, true, false, false, true, true]);
    assert_eq!((&got[2]["fired_price"], &got[2]["fired_at"], &got[1], &got[6]), (&json!(51.0), &json!(NOW), &start[1], &start[6]));

    // Even when the quote service is down the exchange is asked. It names symbols that did not come, unknown exchanges and odd names
    std::fs::write(&p, json!([a("4", "XRP", "upbit", "above", 1.0), a("8", "NOPE", "binance", "above", 1.0), a("9", "A&B", "okx", "above", 1.0), a("10", "A", "bybit", "above", 1.0)]).to_string()).unwrap();
    let e = run(&p, "http://down", NOW, &get, &|_| true).unwrap_err();
    assert!(e.contains("1 rang") && e.contains("NOPEUSDT") && e.contains("A&B") && e.contains("bybit") && !asked.borrow().iter().any(|u| u.contains("A&B")), "{e}");
    std::fs::write(&p, "[]").unwrap();
    run(&p, "http://md", NOW, &|_| panic!(), &|_| panic!()).unwrap();
    std::fs::write(&p, "[{").unwrap();
    assert!(run(&p, "http://md", NOW, &get, &|_| true).is_err() && std::fs::read_to_string(&p).unwrap() == "[{");
}
