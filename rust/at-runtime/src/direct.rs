//! 시세 서비스가 끊겼을 때 거래소에서 직접 받는 길(M102.1 ①) — 보유의 손절·청산이 시세 서비스 하나에 매이지 않게. 앞에는 Python 봇이 하던 일이다.
//! 암호 통신은 시스템 curl 이 한다(크레이트를 늘리지 않는다). 규칙(깊이·계약 크기·환율 출처)은 core/marketdata/service.py 와 같다.
//! shortcut: 요청마다 프로세스 하나, 바이낸스·OKX·업비트만 — 시세 서비스를 Rust 로 옮길 때(M102.4) 접속을 재사용하는 수집기로 바꾼다.
use at_core::fill::Level;
use serde_json::Value;

pub type Res<T> = Result<T, String>;
pub type Fetch = fn(&str) -> Res<Value>;

pub fn curl(url: &str) -> Res<Value> { fetch(url, "8", "1048576") }
/// 거래소의 종목 목록 전체(수 MB) — 명세를 만들 때만.
pub fn curl_big(url: &str) -> Res<Value> { fetch(url, "30", "33554432") }
fn fetch(url: &str, seconds: &str, bytes: &str) -> Res<Value> {
    let o = std::process::Command::new("curl").args(["-sS", "--fail", "-m", seconds, "--max-filesize", bytes, "-A", "generic-client", url]).output().map_err(|e| format!("curl: {e}"))?;
    if !o.status.success() { return Err(format!("{url}: {}", String::from_utf8_lossy(&o.stderr).trim())) }
    serde_json::from_slice(&o.stdout).map_err(|e| format!("{url}: {e}"))
}

enum Venue { Spot(String), Perp(String), Okx(String), Upbit(String) }

/// "BINANCE:BTCUSDT.SPOT" · "BINANCE:XRPUSDT.PERP" · "OKX:SOLUSDT.PERP" · "UPBIT:KRW-XRP.SPOT"
fn venue(inst: &str) -> Res<Venue> {
    let no = || format!("{inst}: no way to ask for this symbol directly");
    let (v, rest) = inst.split_once(':').ok_or_else(no)?;
    let (sym, m) = rest.rsplit_once('.').ok_or_else(no)?;
    Ok(match (v, m) {
        ("BINANCE", "SPOT") => Venue::Spot(sym.into()),
        ("BINANCE", "PERP") => Venue::Perp(sym.into()),
        ("OKX", "PERP") => Venue::Okx(format!("{}-USDT-SWAP", sym.strip_suffix("USDT").ok_or_else(no)?)),
        ("UPBIT", "SPOT") => Venue::Upbit(sym.into()),
        _ => return Err(no()),
    })
}
/// 거래소는 숫자를 글자로도 준다. 수가 아니면 None — 부르는 쪽이 오류로 만든다.
pub fn num(v: &Value) -> Option<f64> { v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|x| x.is_finite()) }

fn head(v: Value) -> Value { match v { Value::Array(a) => a.into_iter().next().unwrap_or_default(), _ => Value::Null } }      // 빈 목록 = null — 부르는 쪽이 종목·값을 확인한다
fn short(v: &Value) -> String { v.to_string().chars().take(200).collect() }
/// OKX 는 오류도 200 으로 준다(code 가 "0" 이 아님, data 는 빈 목록).
fn okx(get: Fetch, path: &str) -> Res<Value> {
    let mut v = get(&format!("https://www.okx.com/api/v5/{path}"))?;
    if v["code"] != "0" || !v["data"].is_array() { return Err(format!("OKX {path}: {}", short(&v))) }
    Ok(v["data"].take())
}

pub fn price(get: Fetch, inst: &str) -> Res<f64> {
    let (v, key, sym, px) = match venue(inst)? {
        Venue::Spot(s) => (get(&format!("https://api.binance.com/api/v3/ticker/price?symbol={s}"))?, "symbol", s, "price"),
        Venue::Perp(s) => (get(&format!("https://fapi.binance.com/fapi/v1/ticker/price?symbol={s}"))?, "symbol", s, "price"),
        Venue::Okx(s) => (head(okx(get, &format!("market/ticker?instId={s}"))?), "instId", s, "last"),
        Venue::Upbit(s) => (head(get(&format!("https://api.upbit.com/v1/ticker?markets={s}"))?), "market", s, "trade_price"),
    };
    num(&v[px]).filter(|p| *p > 0.0 && v[key] == sym.as_str()).ok_or_else(|| format!("{inst} odd price (direct): {}", short(&v)))
}

/// {bids, asks} → (매수 내림차순, 매도 오름차순). 값·순서가 이상하거나 사는 값이 파는 값보다 비싸면 None. lot = 계약 하나의 수량.
pub(crate) fn sides(v: &Value, lot: f64) -> Option<(Vec<Level>, Vec<Level>)> {
    let side = |k: &str, up: bool| -> Option<Vec<Level>> {
        let l = v[k].as_array()?.iter().map(|x| Some(Level { price: num(&x[0]).filter(|p| *p > 0.0)?, size: num(&x[1]).filter(|q| *q >= 0.0)? * lot })).collect::<Option<Vec<_>>>()?;
        l.windows(2).all(|w| (w[0].price < w[1].price) == up).then_some(l)
    };
    let (b, a) = (side("bids", false)?, side("asks", true)?);
    (b.is_empty() || a.is_empty() || b[0].price <= a[0].price).then_some((b, a))
}

pub fn book(get: Fetch, inst: &str) -> Res<(Vec<Level>, Vec<Level>)> {
    let bad = || format!("{inst} odd order book shape (direct)");
    let (v, lot) = match venue(inst)? {
        Venue::Spot(s) => (get(&format!("https://api.binance.com/api/v3/depth?symbol={s}&limit=20"))?, 1.0),
        Venue::Perp(s) => (get(&format!("https://fapi.binance.com/fapi/v1/depth?symbol={s}&limit=20"))?, 1.0),
        Venue::Okx(s) => {      // 수량이 계약 수로 온다(ETH 1계약 = 0.1 ETH)
            let i = head(okx(get, &format!("public/instruments?instType=SWAP&instId={s}"))?);
            let lot = num(&i["ctVal"]).filter(|x| *x > 0.0 && i["instId"] == s.as_str()).ok_or_else(bad)?;
            (head(okx(get, &format!("market/books?instId={s}&sz=20"))?), lot)
        }
        Venue::Upbit(s) => {
            let v = head(get(&format!("https://api.upbit.com/v1/orderbook?markets={s}"))?);
            let u = v["orderbook_units"].as_array().filter(|_| v["market"] == s.as_str()).ok_or_else(bad)?;
            let side = |k: &str| u.iter().take(20).map(|x| serde_json::json!([x[format!("{k}_price")], x[format!("{k}_size")]])).collect::<Vec<_>>();
            (serde_json::json!({"bids": side("bid"), "asks": side("ask")}), 1.0)
        }
    };
    sides(&v, lot).ok_or_else(bad)
}

/// 정산은 길어야 8시간마다 — 이보다 오래 비면 이력이 빠진 것이다(바이낸스·OKX 는 정산 몇 분 안에 이력에 올린다).
const FUNDING_GAP_MS: i64 = 9 * 3_600_000;
/// 정산 이력이 믿을 만한가: 요율이 말이 되고, 같은 정산이 두 번 없고, 끝(또는 지금)까지 이어진다. 처음 쪽 빈칸은 보지 않는다 — 새로 상장한 종목은 원래 없다.
pub(crate) fn settled(inst: &str, e: Vec<(i64, f64)>, start: i64, end: i64) -> Res<Vec<(i64, f64)>> {
    if let Some(x) = e.iter().find(|x| x.1.is_nan() || x.1.abs() >= 1.0 || x.0 < start || x.0 > end) { return Err(format!("{inst} odd value in the funding history {x:?}")) }
    if e.windows(2).any(|w| w[0].0 >= w[1].0) { return Err(format!("{inst} funding history out of order, or the same settlement twice")) }
    let end = end.min((crate::ledger::now_s() * 1e3) as i64);
    let t: Vec<i64> = e.iter().map(|x| x.0).chain([end]).collect();
    if let Some(w) = t.windows(2).find(|w| w[1] - w[0] > FUNDING_GAP_MS) { return Err(format!("{inst} hole in the funding history: {} ~ {}", w[0], w[1])) }
    if e.is_empty() && end - start > FUNDING_GAP_MS { return Err(format!("{inst} hole in the funding history: {start} ~ {end}")) }
    Ok(e)
}

/// 무기한 펀딩 정산 이력(start ≤ 시각 ≤ end, 오래된 것부터). 다 못 받으면 오류 — 일부만으로 정산하지 않는다.
pub fn funding(get: Fetch, inst: &str, start: i64, end: i64) -> Res<Vec<(i64, f64)>> {
    let bad = || format!("{inst} odd funding history shape (direct)");
    let rows = |v: &Value, key: &str, sym: &str| v.as_array().and_then(|a| a.iter().map(|x| Some((num(&x["fundingTime"])? as i64, num(&x["fundingRate"]).filter(|_| x[key] == sym)?))).collect::<Option<Vec<_>>>()).ok_or_else(bad);
    let long = || format!("{inst} funding history too long (direct)");
    let mut e = match venue(inst)? {
        Venue::Perp(s) => {
            let e = rows(&get(&format!("https://fapi.binance.com/fapi/v1/fundingRate?symbol={s}&startTime={start}&endTime={end}&limit=1000"))?, "symbol", &s)?;
            if e.len() >= 1000 { return Err(long()) }
            e
        }
        Venue::Okx(s) => {      // 한 쪽 100건(약 33일), 새것부터 — after 보다 앞선 것을 이어 받는다. 시세 서비스와 같은 10쪽까지
            let (mut e, mut after, mut n) = (vec![], end + 1, 0);
            loop {
                let mut page = rows(&okx(get, &format!("public/funding-rate-history?instId={s}&after={after}&limit=100"))?, "instId", &s)?;
                let (full, oldest) = (page.len() >= 100, page.iter().map(|x| x.0).min());
                e.append(&mut page);
                n += 1;
                match oldest { Some(t) if full && t > start => after = t, _ => break }
                if n == 10 { return Err(long()) }
            }
            e
        }
        _ => return Err(format!("{inst}: a symbol without funding")),
    };
    e.retain(|x| start <= x.0 && x.0 <= end);
    e.sort_by_key(|x| x.0);
    settled(inst, e, start, end)
}

/// 달러/원으로 말이 되는 값인가(1990년 뒤 실제 680~1,960원) — 단위가 바뀐 답을 거른다.
pub fn won(r: f64) -> bool { (500.0..=5000.0).contains(&r) }
/// 달러/원 — 네이버 고시만(시세 서비스의 첫 출처). 실패하면 오류: 다른 출처로 바꾸면 김프가 몇 % 어긋난다.
pub fn fx(get: Fetch) -> Res<f64> {
    let v = get("https://api.stock.naver.com/marketindex/exchange/FX_USDKRW")?;
    let d = if v["exchangeInfo"].is_object() { &v["exchangeInfo"] } else { &v };
    if d["reutersCode"] != "FX_USDKRW" { return Err("the exchange-rate answer is not USD/KRW (direct)".into()) }
    d["closePrice"].as_str().and_then(|s| s.replace(',', "").parse().ok()).or_else(|| d["closePrice"].as_f64()).filter(|r| won(*r)).ok_or_else(|| format!("odd exchange rate (direct) {}", d["closePrice"]))
}
