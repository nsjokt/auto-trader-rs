//! The way straight to the exchange while the market data service is away (M102.1 ①) — so that stops and exits of what we hold do not hang on that one service.
//! The system's curl does the encryption (no extra crate). Rules (depth, contract size, source of the exchange rate) are the same as in the service.
//! shortcut: one process per request, only Binance, OKX and Upbit — reuse connections when this has to carry more than an outage.
use at_core::fill::Level;
use serde_json::Value;

pub type Res<T> = Result<T, String>;
pub type Fetch = fn(&str) -> Res<Value>;

pub fn curl(url: &str) -> Res<Value> { fetch(url, "8", "1048576") }
/// The exchange's whole list of instruments (several MB) — only while specs are made.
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
/// Exchanges also send numbers as text. None when it is not a number — the caller makes it an error.
pub fn num(v: &Value) -> Option<f64> { v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|x| x.is_finite()) }

fn head(v: Value) -> Value { match v { Value::Array(a) => a.into_iter().next().unwrap_or_default(), _ => Value::Null } }      // an empty list = null — the caller checks symbol and value
fn short(v: &Value) -> String { v.to_string().chars().take(200).collect() }
/// OKX sends errors with status 200 too (code is not "0", data is an empty list).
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

/// {bids, asks} → (bids descending, asks ascending). None when a value or the order is odd, or the bid is above the ask. lot = size of one contract.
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
        Venue::Okx(s) => {      // sizes come in contracts (1 ETH contract = 0.1 ETH)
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

/// There is a settlement at least every 8 hours — a longer gap means rows are missing (Binance and OKX add a settlement to the history within minutes).
const FUNDING_GAP_MS: i64 = 9 * 3_600_000;
/// Can the settlement history be trusted: sane rates, no settlement twice, no gap up to the end (or now). A gap at the beginning is not looked at — a newly listed symbol has nothing there.
pub(crate) fn settled(inst: &str, e: Vec<(i64, f64)>, start: i64, end: i64) -> Res<Vec<(i64, f64)>> {
    if let Some(x) = e.iter().find(|x| x.1.is_nan() || x.1.abs() >= 1.0 || x.0 < start || x.0 > end) { return Err(format!("{inst} odd value in the funding history {x:?}")) }
    if e.windows(2).any(|w| w[0].0 >= w[1].0) { return Err(format!("{inst} funding history out of order, or the same settlement twice")) }
    let end = end.min((crate::ledger::now_s() * 1e3) as i64);
    let t: Vec<i64> = e.iter().map(|x| x.0).chain([end]).collect();
    if let Some(w) = t.windows(2).find(|w| w[1] - w[0] > FUNDING_GAP_MS) { return Err(format!("{inst} hole in the funding history: {} ~ {}", w[0], w[1])) }
    if e.is_empty() && end - start > FUNDING_GAP_MS { return Err(format!("{inst} hole in the funding history: {start} ~ {end}")) }
    Ok(e)
}

/// Funding settlements of a perpetual (start ≤ time ≤ end, oldest first). An error when not all came — nothing is settled on a part of them.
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
        Venue::Okx(s) => {      // 100 rows a page (about 33 days), newest first — ask on for what lies before `after`. Up to 10 pages, like the service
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

/// Is this a sane KRW per USD (680 to 1,960 really seen since 1990) — sorts out answers whose unit changed.
pub fn won(r: f64) -> bool { (500.0..=5000.0).contains(&r) }
/// KRW per USD — only the Naver rate (the first source of the service). A failure is an error: another source would shift the kimchi premium by a few %.
pub fn fx(get: Fetch) -> Res<f64> {
    let v = get("https://api.stock.naver.com/marketindex/exchange/FX_USDKRW")?;
    let d = if v["exchangeInfo"].is_object() { &v["exchangeInfo"] } else { &v };
    if d["reutersCode"] != "FX_USDKRW" { return Err("the exchange-rate answer is not USD/KRW (direct)".into()) }
    d["closePrice"].as_str().and_then(|s| s.replace(',', "").parse().ok()).or_else(|| d["closePrice"].as_f64()).filter(|r| won(*r)).ok_or_else(|| format!("odd exchange rate (direct) {}", d["closePrice"]))
}
