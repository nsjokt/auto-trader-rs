//! Reading exchange answers — with real saved answers (2026-12-26, only shortened).
use at_data::venue::{Place::*, *};
use serde_json::{json, Value};

const H: i64 = 3_600_000;
fn v(s: &str) -> Value { serde_json::from_str(s).unwrap() }
fn x(p: Place) -> &'static dyn Exchange { p.exchange().unwrap() }

#[test]
fn ids_name_one_market_and_nothing_else_gets_into_an_address() {
    assert_eq!(parse_id("BINANCE:1000PEPEUSDT.PERP"), Some((BnPerp, "1000PEPE")));
    assert_eq!([parse_id("BINANCE:BTCUSDT.SPOT"), parse_id("OKX:ETHUSDT.PERP"), parse_id("UPBIT:KRW-XRP.SPOT"), parse_id("US:XLE.EQ")], [Some((BnSpot, "BTC")), Some((OkxPerp, "ETH")), Some((Upbit, "XRP")), Some((Us, "XLE"))]);
    for bad in ["", "BTC", "BINANCE:USDT.PERP", "BINANCE:BTCUSDT.EQ", "BYBIT:BTCUSDT.PERP", "BINANCE:btcUSDT.PERP", "BINANCE:A&limit=9USDT.SPOT", "US:../x.EQ", "UPBIT:XRP.SPOT", "BINANCE:AAAAAAAAAAAAAAAAAAAAAUSDT.PERP"] { assert_eq!(parse_id(bad), None, "{bad}") }
}

#[test]
fn asks_only_for_the_bars_that_are_missing() {
    let t = 1_798_250_400_000;
    assert_eq!(bars_url(BnPerp, "SOL", "2h", t, t + 2 * H + 8_000).unwrap(), format!("https://fapi.binance.com/fapi/v1/klines?symbol=SOLUSDT&interval=2h&startTime={t}&limit=3"));
    assert!(bars_url(BnSpot, "SOL", "1m", 0, t).unwrap().ends_with("limit=1000"));
    let near = bars_url(OkxPerp, "ETH", "2h", t, t + 2 * H).unwrap();
    assert_eq!(near, format!("https://www.okx.com/api/v5/market/candles?instId=ETH-USDT-SWAP&bar=2H&before={}&after={}&limit=3", t - 1, t + 6 * H));
    let far = bars_url(OkxPerp, "ETH", "1d", 1_483_228_800_000, t).unwrap();      // old ones from the history address, the window going forward from the start
    assert!(far.contains("history-candles") && far.contains("bar=1Dutc") && far.contains(&format!("after={}&limit=300", 1_483_228_800_000i64 + 300 * 24 * H)), "{far}");
    assert!(bars_url(OkxPerp, "ETH", "8h", t, t).is_err());
}

#[test]
fn volume_is_in_coins_and_a_shifted_row_is_refused() {
    let okx = v(r#"{"code":"0","data":[["1798250400000","1589.84","1591.39","1555.01","1562.85","4203952.67","420395.267","660783387.03997","0"],["1798243200000","1588.3","1593.58","1574.24","1589.84","1695116.64","169511.664","268896407.47076","1"]],"msg":""}"#);
    let r = x(OkxPerp).read_bars(&okx, false, 7).unwrap();
    assert_eq!((r.len(), r[0].open_time, r[0].close, r[0].base_vol, r[0].ingested_at), (1, 1_798_243_200_000, 1589.84, 169_511.664, 7));      // a bar not final yet is left out
    assert_eq!(x(OkxPerp).read_bars(&okx, true, 7).unwrap().iter().map(|r| r.open_time).collect::<Vec<_>>(), [1_798_243_200_000, 1_798_250_400_000]);
    assert_eq!(x(OkxSpot).read_bars(&okx, false, 7).unwrap()[0].base_vol, 1_695_116.64);
    assert!(x(OkxPerp).read_bars(&v(r#"{"code":"51001","data":[],"msg":"Instrument ID does not exist"}"#), false, 7).unwrap_err().contains("51001"));
    let bn = |s: &str| x(BnPerp).read_bars(&v(s), false, 7);
    let good = r#"[[1798156800000,"60.94","61.5","59.7","59.94","1234.5",1798243199999,"74000.1",99,"600.1","36000.2","0"]]"#;
    assert_eq!(bn(good).unwrap()[0].base_vol, 1234.5);
    assert!(bn(&good.replace(r#""0"]"#, "\"0\",1]")).is_err() && bn(&good.replace(r#""60.94","#, "")).is_err());      // a wrong number of fields, or shifted by one
    // Binance's own answer for 2017-09-06T16:00: nobody traded, and the bar closes the moment it opens. It is a bar — refusing it stops the collection of every series that starts before it.
    let still = r#"[[1504713600000,"4619.43000000","4619.43000000","4619.43000000","4619.43000000","0.00000000",1504713600000,"0.00000000",0,"0.00000000","0.00000000","0"]]"#;
    assert_eq!(x(BnSpot).read_bars(&v(still), false, 7).unwrap()[0].open_time, 1_504_713_600_000);
    assert!(x(BnSpot).read_bars(&v(&still.replace(r#""0.00000000",1504713600000"#, r#""0.00000000",1504713599999"#)), false, 7).is_err());      // closed before it opened
    assert!(bn(&good.replace("1798243199999", "1798156800000")).is_err() && bn(&good.replace("61.5", "x")).is_err());
    assert!(bn(r#"{"code":-1121,"msg":"Invalid symbol."}"#).is_err());
    assert_eq!(bn("[]").unwrap(), []);
}

#[test]
fn chart_bars_come_from_the_native_interval_before_a_time() {
    let t = 1_798_250_400_000;                                        // 2026-12-26 02:00 UTC
    assert_eq!(chart_url(Upbit, "XRP", "1d", Some(t), 1000).unwrap(), "https://api.upbit.com/v1/candles/days?market=KRW-XRP&count=200&to=2026-12-26T02%3A00%3A00Z");
    assert_eq!(chart_url(BnSpot, "XRP", "1w", Some(t), 500).unwrap(), format!("https://api.binance.com/api/v3/klines?symbol=XRPUSDT&interval=1w&endTime={}&limit=500", t - 1));
    assert_eq!(chart_url(OkxSpot, "SOL", "2h", None, 500).unwrap(), "https://www.okx.com/api/v5/market/candles?instId=SOL-USDT&bar=2H&limit=300");
    assert!(chart_url(OkxSpot, "SOL", "2h", Some(t), 9).unwrap().contains(&format!("history-candles?instId=SOL-USDT&bar=2H&after={t}&limit=9")));
    assert!(chart_url(Upbit, "XRP", "2h", None, 9).is_err() && chart_url(Us, "XLE", "1d", None, 9).is_err());
    let up = json!([{"market":"KRW-XRP","candle_date_time_utc":"2026-12-26T00:00:00","opening_price":2890.0,"high_price":2900.0,"low_price":2850.0,"trade_price":2860.0,"candle_acc_trade_volume":1.5e7}, {"candle_date_time_utc":"2026-12-25T00:00:00","opening_price":1,"high_price":3,"low_price":1,"trade_price":2,"candle_acc_trade_volume":5}]);
    let r = x(Upbit).read_bars(&up, true, 7).unwrap();
    assert_eq!((r[1].open_time, r[1].close, r[1].base_vol, r[0].open_time), (t - 2 * H, 2860.0, 1.5e7, t - 26 * H));
}

#[test]
fn prices_trades_and_listings() {
    let p = (x(BnSpot).prices().unwrap().1)(&v(r#"[{"symbol":"ETHBTC","price":"0.03187000"},{"symbol":"BCCBTC","price":"0.00000000"}]"#));
    assert_eq!((p.len(), p["ETHBTC"]), (1, (0.03187, 0)));
    assert_eq!((x(OkxPerp).prices().unwrap().1)(&v(r#"{"code":"0","data":[{"instId":"MP-USDT-SWAP","last":"43.494","ts":"1798257573077"}]}"#))["MP-USDT-SWAP"], (43.494, 1_798_257_573_077));
    assert_eq!((x(Upbit).prices().unwrap().1)(&v(r#"[{"market":"KRW-BTC","trade_price":66224000.0,"trade_timestamp":1798257570851}]"#))["KRW-BTC"].0, 66_224_000.0);
    let bn = v(r#"[{"id":1,"price":"59.94","qty":"0.82","quoteQty":"49.1","time":10,"isBuyerMaker":true},{"id":2,"price":"59.95","qty":"2","quoteQty":"1","time":11,"isBuyerMaker":false}]"#);
    assert_eq!((x(BnPerp).trades("X", 1).unwrap().1)(&bn, 1.0).unwrap(), [(10, 59.94, 0.82, false), (11, 59.95, 2.0, true)]);
    let okx = v(r#"{"code":"0","data":[{"instId":"X","side":"sell","sz":"3","px":"2","ts":"12"},{"side":"buy","sz":"1","px":"2","ts":"11"}]}"#);
    assert_eq!((x(OkxPerp).trades("X", 1).unwrap().1)(&okx, 0.1).unwrap(), [(11, 2.0, 0.1, true), (12, 2.0, 0.30000000000000004, false)]);
    assert_eq!((x(Upbit).day("X").unwrap().1)(&json!([{"trade_price": 90.0, "prev_closing_price": 100.0}])).unwrap().1.round(), -10.0);
    assert_eq!((x(BnSpot).day("X").unwrap().1)(&json!({"lastPrice": "5", "priceChangePercent": "-1.25"})), Some((5.0, -1.25)));
    let l = (x(BnPerp).listing("X").unwrap().1)(&json!({"symbols": [{"symbol": "AUSDT", "status": "TRADING"}, {"symbol": "BUSDT", "status": "SETTLING"}]})).unwrap();
    assert!(l.contains_key("AUSDT") && !l.contains_key("BUSDT"));
    assert_eq!((x(OkxPerp).listing("X").unwrap().1)(&json!({"code": "0", "data": [{"instId": "ETH-USDT-SWAP", "state": "live", "ctVal": "0.1"}]})).unwrap()["ETH-USDT-SWAP"], 0.1);
    assert_eq!((read_clock(&json!({"serverTime": 5})), read_clock(&json!({"code": "0", "data": [{"ts": "6"}]})), read_clock(&json!({}))), (Some(5), Some(6), None));
}
