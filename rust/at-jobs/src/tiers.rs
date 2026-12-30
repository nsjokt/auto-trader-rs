//! 유지증거금 단계표 data/maint_tiers.json (한 달에 한 번) — 모의 선물 지갑의 청산가 계산이 읽는다(exchanges/maint_tiers.py · core/rust_seat.py). scripts/fetch_maint_tiers.py 에서 옮김.
//!   okx = [[코인 수량 하한, 상한, 비율, 0]] · bybit = [[금액 하한, 상한, 비율, 공제]] · binance = 서명 키가 있어야 받는다 → 늘 옛 값 그대로.
//! 못 받았거나 모양이 틀린 거래소는 옛 값을 두고 오류로 끝난다.
use crate::web::{json, num, Get};
use crate::Res;
use at_runtime::replay::iso_utc;
use serde_json::{json, Map, Value};
use std::path::Path;

const COINS: [&str; 3] = ["ETH", "SOL", "BTC"];

type Rows = Vec<[f64; 4]>;
fn okx(get: Get, c: &str) -> Res<Option<Rows>> {
    let lot = num(&json(get, &format!("https://www.okx.com/api/v5/public/instruments?instType=SWAP&instId={c}-USDT-SWAP"))?["data"][0]["ctVal"]).filter(|x| *x > 0.0);
    let v = json(get, &format!("https://www.okx.com/api/v5/public/position-tiers?instType=SWAP&tdMode=cross&instFamily={c}-USDT"))?;
    Ok(v["data"].as_array().and_then(|a| a.iter().map(|x| Some([num(&x["minSz"])? * lot?, num(&x["maxSz"])? * lot?, num(&x["mmr"])?, 0.0])).collect()))
}
fn bybit(get: Get, c: &str) -> Res<Option<Rows>> {
    let v = json(get, &format!("https://api.bybit.com/v5/market/risk-limit?category=linear&symbol={c}USDT"))?;
    let rows: Option<Rows> = v["result"]["list"].as_array().and_then(|a| a.iter().map(|x| Some([0.0, num(&x["riskLimitValue"])?, num(&x["maintenanceMargin"])?, if x["mmDeduction"] == "" || x["mmDeduction"].is_null() { 0.0 } else { num(&x["mmDeduction"])? }])).collect());
    Ok(rows.map(|mut r| {
        r.sort_by(|a, b| a[1].total_cmp(&b[1]));
        for i in 1..r.len() { r[i][0] = r[i - 1][1] }
        r
    }))
}
/// 한 거래소의 모든 코인. 하나라도 모양이 틀리면 그 거래소는 통째로 안 받는다.
fn venue(get: Get, f: fn(Get, &str) -> Res<Option<Rows>>) -> Res<Value> {
    let mut out = Map::new();
    for c in COINS {
        let mut r = f(get, c)?.ok_or_else(|| format!("{c} odd shape"))?;
        r.sort_by(|a, b| a[1].total_cmp(&b[1]));      // 읽는 쪽은 앞에서부터 상한을 견준다
        if r.is_empty() || r.iter().any(|x| !(x[2] > 0.0 && x[2] < 1.0 && x[1] > x[0] && x[0] >= 0.0 && x[3] >= 0.0)) { return Err(format!("{c} odd value")) }
        // Do the tiers join: start at 0, each at the end of the one before (OKX leaves 0.01 contract between), the rate never falls with size. A missing tier makes the liquidation price wrong
        if r[0][0] != 0.0 || r.windows(2).any(|w| w[1][0] < w[0][1] || w[1][0] > w[0][1] * 1.01 || w[1][2] < w[0][2]) { return Err(format!("{c} the tiers do not join")) }
        out.insert(format!("{c}USDT"), json!(r));
    }
    Ok(out.into())
}

pub fn run(path: &Path, now_us: i64, get: Get) -> Res<String> {
    let mut d: Value = match std::fs::read(path) {
        Ok(b) => serde_json::from_slice(&b).ok().filter(Value::is_object).ok_or_else(|| format!("{}: broken — writing over it would drop the Binance part, which cannot be fetched", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let (now, mut bad) = (iso_utc(now_us), vec![]);
    if !d["updated_at"].is_object() { d["updated_at"] = json!({}) }
    for (name, f) in [("okx", okx as fn(Get, &str) -> _), ("bybit", bybit)] {
        match venue(get, f) { Ok(v) => { d[name] = v; d["updated_at"][name] = now.clone().into() } Err(e) => bad.push(format!("{name}: {e}")) }
    }
    if bad.len() < 2 { d["fetched_at"] = now.into(); crate::replace(path, &d.to_string())? }
    let n = |k: &str| d[k].as_object().map_or(0, Map::len);
    let said = format!("maintenance margin table: binance {} (old values) · okx {} · bybit {}", n("binance"), n("okx"), n("bybit"));
    if bad.is_empty() { Ok(said) } else { Err(format!("{said} · old values kept for — {}", bad.join(" / "))) }
}
