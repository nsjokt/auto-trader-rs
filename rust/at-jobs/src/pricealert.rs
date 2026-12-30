//! 차트에서 건 가격 알림(data/price_alerts.json) — 넘어섰으면 메신저로 한 번. 화면 서버(at-web)도 같은 파일을 고치므로 price_alerts.lock 을 잡고 고친다. 매매와 무관.
//! 가격 = 시세 서비스가 이미 받고 있는 값만 읽는다(/prices). 거기 없는 종목을 서비스에 물으면(/price) 새로 등록돼 계속 받게 되므로, 그런 종목은 거래소에 직접 묻는다.
use crate::web::{json, num, Get};
use crate::Res;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::{self, File};
use std::path::Path;

const FRESH_MS: f64 = 60_000.0;

/// 파일이 없을 때만 빈 목록 — 깨진 파일을 빈 목록으로 읽고 저장하면 걸려 있던 알림이 모두 사라진다.
fn load(p: &Path) -> Res<Vec<Value>> {
    match fs::read(p) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: broken content ({e}) — no alert rings until it is repaired", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}
fn mark(p: &Path, id: &Value, px: f64, now: f64) -> Res<()> {
    let e = |x: std::io::Error| format!("price_alerts.lock: {x}");
    let lock = File::options().create(true).append(true).open(p.with_extension("lock")).map_err(e)?;
    lock.lock().map_err(e)?;
    let mut all = load(p)?;
    for a in all.iter_mut().filter(|a| a["id"] == *id) { (a["triggered"], a["fired_price"], a["fired_at"]) = (true.into(), px.into(), now.into()) }
    crate::replace(p, &serde_json::to_string_pretty(&all).unwrap())
}

/// 유효 숫자 열 자리, 천 단위 쉼표.
pub fn num_text(x: f64) -> String {
    let t = format!("{x:.9e}").parse::<f64>().unwrap().to_string();
    let (i, f) = t.split_once('.').map_or((t.as_str(), String::new()), |(i, f)| (i, format!(".{f}")));
    let mut out = String::new();
    for (k, c) in i.chars().enumerate() { if k > 0 && (i.len() - k) % 3 == 0 { out.push(',') } out.push(c) }
    out + &f
}

fn price(have: &Value, get: Get, now: f64, coin: &str, ex: &str) -> Res<f64> {
    let (inst, url, at) = match ex {
        "upbit" => (format!("UPBIT:KRW-{coin}.SPOT"), format!("https://api.upbit.com/v1/ticker?markets=KRW-{coin}"), "/0/trade_price"),
        "binance" => (format!("BINANCE:{coin}USDT.SPOT"), format!("https://api.binance.com/api/v3/ticker/price?symbol={coin}USDT"), "/price"),
        "okx" => (format!("OKX:{coin}USDT.SPOT"), format!("https://www.okx.com/api/v5/market/ticker?instId={coin}-USDT"), "/data/0/last"),
        _ => return Err(format!("unknown exchange {ex}")),
    };
    if !coin.bytes().all(|c| c.is_ascii_alphanumeric()) { return Err(format!("odd symbol name {coin}")) }      // it goes into the address as it is
    let p = &have["prices"][&inst];
    if let Some(x) = num(&p["px"]).filter(|x| *x > 0.0 && num(&p["recv"]).is_some_and(|t| now * 1000.0 - t <= FRESH_MS)) { return Ok(x) }
    json(get, &url)?.pointer(at).and_then(num).filter(|x| *x > 0.0).ok_or_else(|| format!("{coin}/{ex} odd shape of the last price"))
}

/// say = 메신저로 보내고 갔으면 true. 간 것만 '울림'으로 적는다 — 못 간 것은 다음 차례에 다시(그때도 가격이 선 너머에 있으면).
pub fn run(p: &Path, md: &str, now: f64, get: Get, say: &dyn Fn(&str) -> bool) -> Res<String> {
    let active: Vec<Value> = load(p)?.into_iter().filter(|a| a["triggered"] != true).collect();
    if active.is_empty() { return Ok("0 alerts set".into()) }
    let mut bad = vec![];
    let have = json(get, &format!("{md}/prices")).unwrap_or_else(|e| { eprintln!("could not read the prices of the market data service, asking the exchange directly: {e}"); Value::Null });
    let (mut seen, mut fired) = (HashMap::new(), 0);
    for a in &active {
        let (Some(coin), Some(ex), Some(line), Some(up)) = (a["coin"].as_str(), a["exchange"].as_str(), num(&a["price"]), match a["dir"].as_str() { Some("above") => Some(true), Some("below") => Some(false), _ => None }) else { bad.push(format!("odd shape of an alert {}", a["id"])); continue };
        let px = match seen.entry((coin, ex)).or_insert_with(|| price(&have, get, now, coin, ex)) { Ok(x) => *x, Err(e) => { if !bad.contains(e) { bad.push(e.clone()) } continue } };
        if if up { px < line } else { px > line } { continue }
        let note = a["note"].as_str().filter(|n| !n.is_empty()).map_or(String::new(), |n| format!(" — {n}"));
        if !say(&format!("🔔 Price alert: {coin}/{ex} {} through {} (now {}){note}", if up { "▲ up" } else { "▼ down" }, num_text(line), num_text(px))) { bad.push(format!("{coin}/{ex} the alert could not be sent — again next time")); continue }
        fired += 1;
        if let Err(e) = mark(p, &a["id"], px, now) { bad.push(e) }      // 뒤 알림은 계속 본다
    }
    let said = format!("{} alerts set · {fired} rang", active.len());
    if bad.is_empty() { Ok(said) } else { Err(format!("{said} · {}", bad.join(" / "))) }
}
