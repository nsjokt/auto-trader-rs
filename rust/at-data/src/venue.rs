//! 거래소마다 다른 것은 여기만: 종목 이름, 물을 주소, 답 읽기. 통신은 하지 않는다(보내는 것은 door.rs).
use crate::{calendar as cal, store::Row};
use at_runtime::{data::Res, store::tf_ms};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Place { BnPerp, BnSpot, OkxPerp, OkxSpot, Upbit, Us }
use Place::*;

/// 거래소는 숫자를 글자로도 준다.
fn num(v: &Value) -> Option<f64> { v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|x| x.is_finite()) }
fn ms(v: &Value) -> Option<i64> { v.as_i64().or_else(|| v.as_str()?.parse().ok()) }

/// "BINANCE:BTCUSDT.PERP" → (바이낸스 무기한, "BTC"). 모르는 모양 = None.
pub fn parse_id(id: &str) -> Option<(Place, &str)> {
    let (v, rest) = id.split_once(':')?;
    let (sym, m) = rest.rsplit_once('.')?;
    let (p, base) = match (v, m) {
        ("BINANCE", "PERP") => (BnPerp, sym.strip_suffix("USDT")?),
        ("BINANCE", "SPOT") => (BnSpot, sym.strip_suffix("USDT")?),
        ("OKX", "PERP") => (OkxPerp, sym.strip_suffix("USDT")?),
        ("OKX", "SPOT") => (OkxSpot, sym.strip_suffix("USDT")?),
        ("UPBIT", "SPOT") => (Upbit, sym.strip_prefix("KRW-")?),
        ("US", "EQ") => (Us, sym),
        _ => return None,
    };
    let ok = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || p == Us && c == '-';
    ((1..=20).contains(&base.len()) && base.chars().all(ok)).then_some((p, base))
}

impl Place {
    /// 저장소 폴더 이름(거래소, 시장)
    pub fn folder(self) -> (&'static str, &'static str) { match self { BnPerp => ("binance", "perp"), BnSpot => ("binance", "spot"), OkxPerp => ("okx", "perp"), OkxSpot => ("okx", "spot"), Upbit => ("upbit", "spot"), Us => ("us", "equity") } }
    /// 요청 문이 쓰는 이름(쉬는 단위). 바이낸스는 현물과 선물의 한도가 따로다.
    pub fn door(self) -> &'static str { match self { BnPerp => "binance_perp", BnSpot => "binance_spot", OkxPerp | OkxSpot => "okx", Upbit => "upbit", Us => "yahoo" } }
    pub fn symbol(self, base: &str) -> String { match self { BnPerp | BnSpot => format!("{base}USDT"), OkxPerp => format!("{base}-USDT-SWAP"), OkxSpot => format!("{base}-USDT"), Upbit => format!("KRW-{base}"), Us => base.into() } }
    fn api(self) -> &'static str { match self { BnPerp => "https://fapi.binance.com/fapi/v1", BnSpot => "https://api.binance.com/api/v3", OkxPerp | OkxSpot => "https://www.okx.com/api/v5", Upbit => "https://api.upbit.com/v1", Us => "" } }
}

/// OKX 의 봉 이름. 일봉부터는 UTC 자정에 여는 것을 고른다(그냥 1D 는 홍콩 자정).
fn okx_bar(tf: &str) -> Option<&'static str> {
    Some(match tf { "1m" => "1m", "3m" => "3m", "5m" => "5m", "15m" => "15m", "30m" => "30m", "1h" => "1H", "2h" => "2H", "4h" => "4H", "6h" => "6Hutc", "12h" => "12Hutc", "1d" => "1Dutc", "1w" => "1Wutc", "1M" => "1Mutc", _ => return None })
}
/// 거래소가 그 주기를 주나.
pub fn has_tf(p: Place, tf: &str) -> bool {
    match p {
        BnPerp | BnSpot => ["1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "6h", "8h", "12h", "1d", "3d", "1w", "1M"].contains(&tf),
        OkxPerp | OkxSpot => okx_bar(tf).is_some(),
        Upbit => upbit_path(tf).is_some(),
        Us => tf == "1d",
    }
}

/// 한 번에 받는 봉 수
pub fn page(p: Place) -> i64 { match p { BnPerp | BnSpot => 1000, OkxPerp | OkxSpot => 300, _ => 200 } }

/// since(포함)부터 앞으로 n봉. 거래소가 주는 만큼만 묻는다 — 필요한 것보다 많이 물으면 한도를 몇 배로 쓴다(12-23).
pub fn bars_url(p: Place, base: &str, tf: &str, since: i64, now_ms: i64) -> Res<String> {
    let (step, sym) = (tf_ms(tf)?, p.symbol(base));
    let left = (now_ms - since).div_euclid(step) + 2;
    let n = left.clamp(1, page(p));
    Ok(match p {
        BnPerp | BnSpot => format!("{}/klines?symbol={sym}&interval={tf}&startTime={since}&limit={n}", p.api()),
        OkxPerp | OkxSpot => {
            let bar = okx_bar(tf).ok_or_else(|| format!("okx 가 {tf} 주기를 안 줌"))?;
            let path = if left <= 1000 { "candles" } else { "history-candles" };      // candles 는 최근 1,440봉까지만
            format!("{}/market/{path}?instId={sym}&bar={bar}&before={}&after={}&limit={n}", p.api(), since - 1, since + n * step)
        }
        _ => return Err(format!("{base}: 봉을 모으지 않는 거래소")),
    })
}

fn row(t: i64, x: [&Value; 5], now_ms: i64) -> Option<Row> {
    let [open, high, low, close, base_vol] = x.map(num);
    Some(Row { open_time: t, open: open?, high: high?, low: low?, close: close?, base_vol: base_vol?, quote_vol: None, source: "rest".into(), ingested_at: now_ms, gate_version: 0, flag: 0 })
}

/// 봉 답 → 시각순. 모양이 다르면 하나도 쓰지 않는다. open_too = 아직 안 끝난 봉도(차트용).
/// 거래량은 코인 수: OKX 무기한은 계약 수(vol)가 아니라 volCcy, 현물은 vol 이 코인 수다(현물의 volCcy 는 달러).
pub fn read_bars(p: Place, v: &Value, open_too: bool, now_ms: i64) -> Res<Vec<Row>> {
    let bad = |x: &Value| format!("봉 모양 이상 {}", x.to_string().chars().take(160).collect::<String>());
    let list = match p { BnPerp | BnSpot | Upbit => v, _ if v["code"] == "0" => &v["data"], _ => return Err(bad(v)) };
    let mut out = vec![];
    for x in list.as_array().ok_or_else(|| bad(v))? {
        let r = match p {
            // 12칸이고 닫는 시각이 여는 시각 뒤여야 한다 — 칸이 하나 밀린 답은 값이 그럴듯해서 관문을 지나간다
            BnPerp | BnSpot => (x.as_array().is_some_and(|a| a.len() == 12) && ms(&x[6]) > ms(&x[0])).then(|| row(ms(&x[0])?, [&x[1], &x[2], &x[3], &x[4], &x[5]], now_ms)).flatten(),
            Upbit => iso_ms(x["candle_date_time_utc"].as_str().unwrap_or("")).and_then(|t| row(t, [&x["opening_price"], &x["high_price"], &x["low_price"], &x["trade_price"], &x["candle_acc_trade_volume"]], now_ms)),
            _ => {
                if !x.as_array().is_some_and(|a| a.len() == 9) || !(x[8] == "0" || x[8] == "1") { return Err(bad(x)) }
                if x[8] == "0" && !open_too { continue }                  // 거래소가 아직 확정하지 않은 봉
                ms(&x[0]).and_then(|t| row(t, [&x[1], &x[2], &x[3], &x[4], &x[if p == OkxPerp { 6 } else { 5 }]], now_ms))
            }
        };
        out.push(r.ok_or_else(|| bad(x))?);
    }
    out.sort_by_key(|r| r.open_time);
    Ok(out)
}

/// "2026-12-26T03:00:00" → ms
fn iso_ms(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();      // 수가 아님 = None → read_bars 가 답 전체를 오류로
    Some(cal::day(n(0, 4)?, n(5, 7)?, n(8, 10)?) * cal::DAY_MS + (n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?) * 1000)
}

fn upbit_path(tf: &str) -> Option<&'static str> {
    Some(match tf { "1m" => "minutes/1", "3m" => "minutes/3", "5m" => "minutes/5", "15m" => "minutes/15", "30m" => "minutes/30", "1h" => "minutes/60", "4h" => "minutes/240", "1d" => "days", "1w" => "weeks", "1M" => "months", _ => return None })
}

/// 차트용: before(제외) 앞의 봉 n개, 없으면 가장 최근.
pub fn chart_url(p: Place, base: &str, tf: &str, before: Option<i64>, n: i64) -> Res<String> {
    if !has_tf(p, tf) || p == Us { return Err(format!("{} 가 {tf} 주기를 안 줌", p.door())) }
    let (sym, n) = (p.symbol(base), n.clamp(1, page(p)));
    Ok(match p {
        Upbit => format!("{}/candles/{}?market={sym}&count={n}{}", p.api(), upbit_path(tf).unwrap_or(""), before.map_or(String::new(), |t| format!("&to={}Z", at_core::fill::py_naive_str(t * 1000)[..19].replace(' ', "T").replace(':', "%3A")))),
        BnPerp | BnSpot => format!("{}/klines?symbol={sym}&interval={tf}{}&limit={n}", p.api(), before.map_or(String::new(), |t| format!("&endTime={}", t - 1))),
        _ => format!("{}/market/{}?instId={sym}&bar={}{}&limit={n}", p.api(), if before.is_some() { "history-candles" } else { "candles" }, okx_bar(tf).unwrap_or(""), before.map_or(String::new(), |t| format!("&after={t}"))),
    })
}

pub fn clock_url(p: Place) -> Option<String> { match p { BnPerp | BnSpot => Some(format!("{}/time", p.api())), OkxPerp | OkxSpot => Some(format!("{}/public/time", p.api())), _ => None } }
pub fn read_clock(v: &Value) -> Option<i64> { ms(&v["serverTime"]).or_else(|| ms(&v["data"][0]["ts"])).filter(|t| *t > 0) }

/// 전체 현재가 한 번
pub fn prices_url(p: Place) -> Option<String> { Some(match p { BnPerp | BnSpot => format!("{}/ticker/price", p.api()), OkxPerp => format!("{}/market/tickers?instType=SWAP", p.api()), Upbit => format!("{}/ticker/all?quote_currencies=KRW", p.api()), _ => return None }) }
/// 거래소 종목 이름 → (가격, 거래소 시각 — 없으면 0). 가격이 0 인 종목(상장폐지)은 뺀다. 목록이 없으면 빈 것 — 부르는 쪽(poll_prices)이 오류로 센다.
pub fn read_prices(p: Place, v: &Value) -> HashMap<String, (f64, i64)> {
    let (sym, px, at) = match p { Upbit => ("market", "trade_price", "trade_timestamp"), OkxPerp => ("instId", "last", "ts"), _ => ("symbol", "price", "time") };
    let list = if p == OkxPerp { &v["data"] } else { v };
    list.as_array().into_iter().flatten().filter_map(|x| Some((x[sym].as_str()?.to_string(), (num(&x[px]).filter(|p| *p > 0.0)?, ms(&x[at]).unwrap_or(0))))).collect()
}

/// 하루 변동(차트 옆 관심 목록): 가격과 %.
pub fn day_url(p: Place, base: &str) -> Option<String> {
    let s = p.symbol(base);
    Some(match p { BnPerp | BnSpot => format!("{}/ticker/24hr?symbol={s}", p.api()), OkxPerp | OkxSpot => format!("{}/market/ticker?instId={s}", p.api()), Upbit => format!("{}/ticker?markets={s}", p.api()), Us => return None })
}
pub fn read_day(p: Place, v: &Value) -> Option<(f64, f64)> {
    let from = |px: &Value, was: &Value| Some((num(px)?, (num(px)? / num(was).filter(|x| *x > 0.0)? - 1.0) * 100.0));
    match p { BnPerp | BnSpot => Some((num(&v["lastPrice"])?, num(&v["priceChangePercent"])?)), Upbit => from(&v[0]["trade_price"], &v[0]["prev_closing_price"]), _ => from(&v["data"][0]["last"], &v["data"][0]["open24h"]) }
}

pub fn trades_url(p: Place, base: &str, n: i64) -> Option<String> { let s = p.symbol(base); Some(match p { BnPerp | BnSpot => format!("{}/trades?symbol={s}&limit={n}", p.api()), OkxPerp | OkxSpot => format!("{}/market/trades?instId={s}&limit={n}", p.api()), _ => return None }) }
/// 방금 체결된 것 (ms, 가격, 코인 수, 산 쪽이 때렸나), 오래된 것부터. lot = 수량 1이 코인 몇 개인가(OKX 무기한은 계약 수로 온다).
pub fn read_trades(p: Place, v: &Value, lot: f64) -> Option<Vec<(i64, f64, f64, bool)>> {
    let bn = matches!(p, BnPerp | BnSpot);
    let mut out = (if bn { v } else { &v["data"] }).as_array()?.iter().map(|x| Some(if bn { (ms(&x["time"])?, num(&x["price"])?, num(&x["qty"])?, !x["isBuyerMaker"].as_bool()?) } else { (ms(&x["ts"])?, num(&x["px"])?, num(&x["sz"])? * lot, x["side"] == "buy") })).collect::<Option<Vec<_>>>()?;
    if !bn { out.reverse() }
    Some(out)
}

/// 종목 정보를 물을 주소. 바이낸스 무기한은 한 종목만 묻는 길이 없다(전체 1.2MB, 무게 1).
pub fn info_url(p: Place, base: &str) -> Option<String> {
    let s = p.symbol(base);
    Some(match p { BnPerp => format!("{}/exchangeInfo", p.api()), BnSpot => format!("{}/exchangeInfo?symbol={s}", p.api()), OkxPerp => format!("{}/public/instruments?instType=SWAP&instId={s}", p.api()), OkxSpot => format!("{}/public/instruments?instType=SPOT&instId={s}", p.api()), _ => return None })
}
/// 지금 거래되는 종목들과 계약 크기(코인 수). 목록이 없거나 빈 답은 오류 — "모두 상장폐지"로 읽지 않는다(없는 종목이면 거래소가 오류 코드로 답한다).
pub fn read_listed(p: Place, v: &Value) -> Res<HashMap<String, f64>> {
    let bn = matches!(p, BnPerp | BnSpot);
    let l = v[if bn { "symbols" } else { "data" }].as_array().filter(|a| !a.is_empty()).ok_or_else(|| format!("종목 목록이 빔 {}", v.to_string().chars().take(160).collect::<String>()))?;
    Ok(match p {
        BnPerp | BnSpot => l.iter().filter(|x| x["status"] == "TRADING").filter_map(|x| Some((x["symbol"].as_str()?.into(), 1.0))).collect(),
        _ => l.iter().filter(|x| x["state"] == "live").filter_map(|x| Some((x["instId"].as_str()?.into(), if p == OkxPerp { num(&x["ctVal"]).filter(|c| *c > 0.0)? } else { 1.0 }))).collect(),
    })
}
