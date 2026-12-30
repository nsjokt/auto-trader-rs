//! 차트가 부르는 계산과 국면·거시 신호.
use crate::calc::{chart, magnify, round};
use crate::ctx::{each, Ctx};
use crate::ledger::{arr, main_db, rows};
use crate::route::{get, Grade, Route, Weight};
use at_data::httpd::{Req, Resp};
use at_runtime::{data::{read_cols, read_minutes, Res}, replay::parse_iso};
use serde_json::{json, Value};

pub const ROUTES: &[Route] = &[
    Route { method: "POST", path: "/api/indicators/compute", grade: Grade::Read, weight: Weight::Light, call: compute },      // 계산만 한다
    get("/api/magnify", Weight::Heavy, magnifier),
    get("/api/regime", Weight::Heavy, regime),
];

const MAX_BARS: usize = 20_000;
const MAX_INDICATORS: usize = 50;
fn compute(_: &Ctx, q: &Req, _: &[&str]) -> Resp {
    let Ok(v) = serde_json::from_slice::<Value>(&q.body) else { return Resp::error(400, "the body is not JSON") };
    let n = |k: &str| v[k].as_array().map(Vec::len);
    let (Some(bars), Some(kinds)) = (n("candles"), n("indicators")) else { return Resp::error(400, "candles and indicators must be lists") };
    if bars > MAX_BARS || kinds > MAX_INDICATORS { return Resp::error(413, &format!("at most {MAX_BARS} bars and {MAX_INDICATORS} indicators at a time")) }
    let d = chart::compute(&v);
    Resp::json(if d["error"].is_null() { 200 } else { 422 }, &d)
}

fn seconds(iv: &str) -> Option<i64> {
    let (n, unit) = iv.split_at_checked(iv.len().checked_sub(1)?)?;
    Some(n.parse::<i64>().ok().filter(|n| (1..=60).contains(n))? * match unit { "m" => 60, "h" | "H" => 3600, "d" | "D" => 86_400, "w" | "W" => 604_800, _ => return None })
}
/// 확정 봉 하나의 봉 안 경로. 작은 봉 파일이 있으면 그것, 없으면 가정한 길이라고 적어서.
fn magnifier(cx: &Ctx, q: &Req, _: &[&str]) -> Resp {
    let arg = |k: &str| q.arg(k).unwrap_or("");
    let (coin, at, iv) = (arg("coin"), arg("bar_time"), q.arg("interval").unwrap_or("2h"));
    if !(1..=15).contains(&coin.len()) || !coin.bytes().all(|b| b.is_ascii_alphanumeric()) { return Resp::error(400, "odd symbol name") }
    let Ok(t) = parse_iso(&if at.len() == 10 { format!("{at}T00:00:00") } else { at.trim_end_matches('Z').into() }) else { return Resp::error(400, "odd bar time") };
    let Some(sec) = seconds(iv) else { return Resp::error(400, "unknown bar interval") };
    let Some(v) = ["o", "h", "l", "c"].iter().map(|k| arg(k).parse::<f64>().ok().filter(|x| x.is_finite())).collect::<Option<Vec<_>>>() else { return Resp::error(400, "o, h, l and c are numbers") };
    let t = t.div_euclid(1_000_000);
    // 그 봉의 시간이 다 있는(거래가 없어 빠진 것 1% 까지) 파일 가운데 가장 잘게 나눈 것 — 5·10·30초봉은 더 받지 않는 파일이라 옛 봉에만 맞는다
    let read = || -> Res<(&'static str, Vec<magnify::Ohlc>)> {
        for (tf, step) in [("5s", 5), ("10s", 10), ("30s", 30), ("5m", 300)] {
            let p = cx.root.join("data/ohlcv").join(if tf == "5m" { format!("OKX_{coin}_USDT_SWAP_5m.parquet") } else { format!("{coin}USDT_{tf}.parquet") });
            if !p.exists() { continue }
            let at = read_cols(&p, &["open_time"])?.remove(0).i()?;
            let n = at.iter().filter(|x| (t..t + sec).contains(&x.div_euclid(1_000_000_000))).count() as i64;
            if !(sec * 99 / 100..=sec).contains(&(n * step)) { continue }
            let m = read_minutes(&[p])?;
            return Ok((tf, (0..m.t.len()).map(|i| (m.t[i] as i64, m.o[i], m.h[i], m.l[i], m.c[i])).collect()))
        }
        Ok(("", vec![]))
    };
    let (tf, bars) = match read() { Ok(x) => x, Err(e) => { eprintln!("magnifier {coin}: {e}"); return Resp::error(503, "could not read the file of small bars") } };
    Resp::json(200, &magnify::magnify((t, v[0], v[1], v[2], v[3]), sec, (tf, &bars)))
}

/// FRED 자료 이름 · 코인에 좋은 쪽이 +인 무게.
const SIGNALS: [(&str, f64); 5] = [("DTWEXBGS", -0.30), ("VIXCLS", -0.20), ("DGS10", -0.20), ("M2SL", 0.20), ("WALCL", 0.10)];
/// 마지막 값과 한 달 전 값 대비 변화. 답은 새것부터, 휴장일 값은 "."
fn signal(d: &Value) -> Option<(f64, Option<f64>)> {
    let v: Vec<(&str, f64)> = d["observations"].as_array()?.iter().filter_map(|o| Some((o["date"].as_str()?, o["value"].as_str()?.parse().ok()?))).collect();
    let (day, last) = *v.first()?;
    let cut = at_data::calendar::iso(parse_iso(&format!("{day}T00:00:00")).ok()?.div_euclid(86_400_000_000) - 30);
    Some((last, v.iter().find(|x| x.0 <= cut.as_str()).filter(|x| x.1 != 0.0).map(|x| last / x.1 - 1.0)))
}
fn macros(cx: &Ctx) -> Res<Value> {
    let day = |back: f64| cx.ago(back * 86_400.0)[..10].to_string();
    let got: Vec<Res<(f64, Option<f64>)>> = each(&SIGNALS, |(id, _)| {
        let d = (cx.web)(&format!("https://api.stlouisfed.org/fred/series/observations?series_id={id}&api_key={}&file_type=json&observation_start={}&observation_end={}&sort_order=desc&limit=60", cx.fred_key, day(if *id == "M2SL" { 120.0 } else { 60.0 }), day(0.0)), 10);      // M2 는 월간이고 늦게 나온다 — 60일 창에서는 달의 어느 날이냐에 따라 한 달 전 값이나 값 전부가 빠진다
        if let Err(e) = &d { eprintln!("FRED {id}: {e}") }
        signal(&d?).ok_or("not one usable value".into())
    });
    // 하나라도 못 받으면 점수를 내지 않는다 — 빠진 신호를 0 으로 센 점수는 잰 값처럼 보인다
    let lost: Vec<String> = SIGNALS.iter().zip(&got).filter_map(|((id, _), g)| Some(format!("{id}: {}", g.as_ref().err()?))).collect();
    if !lost.is_empty() { return Err(lost.join(", ")) }
    // 한 달에 5% 움직이면 그 신호는 최대. 한 달 전 값이 아직 없는 자료(월간)는 변화를 셈하지 않는다
    let parts: Vec<f64> = SIGNALS.iter().zip(&got).filter_map(|((_, w), g)| Some(w * (g.as_ref().ok()?.1? / 0.05).clamp(-1.0, 1.0))).collect();
    if parts.is_empty() { return Err("not one usable value".into()) }      // 0 points and neutral are not measured values
    let score: f64 = parts.iter().sum();
    Ok(json!({"score": round(score, 4), "regime": if score > 0.30 { "bull" } else if score < -0.30 { "bear" } else { "neutral" },
        "signals": SIGNALS.iter().zip(got).filter_map(|((id, _), g)| g.ok().map(|g| (id.to_string(), json!({"value": g.0, "change_30d_pct": g.1})))).collect::<serde_json::Map<_, _>>()}))
}
/// 메신저 !regime · !macro 가 읽는다. 지금 국면은 봇이 정하던 값이라 없다(Rust 엔진은 국면을 쓰지 않는다). 읽지 못한 부분은 그 부분의 _error 로.
fn regime(cx: &Ctx, _: &Req, _: &[&str]) -> Resp {
    let mut out = json!({"active_in_regime": [], "blocked_in_regime": [], "history": []});
    let c = main_db(cx);
    let read = |sql: &str| c.as_ref().map_err(Clone::clone).and_then(|c| rows(c, sql, []));
    match read("SELECT engine_name, active, effective_active FROM engine_control ORDER BY strategy_type, engine_name") {
        Ok(l) => {
            for (k, on) in [("active_in_regime", true), ("blocked_in_regime", false)] { out[k] = l.iter().filter(|r| r["active"] == 1 && (r["effective_active"] == 1) == on).map(|r| r["engine_name"].clone()).collect() }
        }
        Err(e) => out["engines_error"] = json!(e),
    }
    match read("SELECT timestamp, message FROM events WHERE event_type = 'regime_change' ORDER BY id DESC LIMIT 10") { Ok(l) => out["history"] = arr(l), Err(e) => out["history_error"] = json!(e) }
    if cx.fred_key.is_empty() { out["macro"] = json!({"enabled": false}) } else { match cx.memo.get(cx, "macro", 600.0, || macros(cx)) { Ok(m) => out["macro"] = m, Err(e) => out["macro_error"] = json!(format!("FRED: {e}")) } }
    Resp::json(200, &out)
}
