//! 차트의 봉과 관심 종목의 지금가. 코인은 시세 서비스의 지나가는 조회(/pass — 저장도 등록도 하지 않는다), 주식은 일봉 파일.
use crate::calc::round;
use crate::ctx::{each, stamp, Ctx};
use crate::ledger as led;
use crate::read_ledger::{ok, plain};
use crate::route::{get, Route, Weight::Light};
use crate::strategy::{self, PLANS};
use at_data::{httpd::{Req, Resp}, venue::{by_chart_name, has_tf}};
use at_runtime::{data::{read_candles, read_daily, Res}, replay::FxTable};
use serde_json::{json, Value};
use std::collections::HashMap;

pub const ROUTES: &[Route] = &[
    get("/api/tv/candles", Light, |cx, q, _| chart(cx, q, q.arg("coin").unwrap_or("BTC"), "1d")),
    get("/api/live/{strategy}/{coin}", Light, live),
    get("/api/live/{strategy}/{coin}/history", Light, live),
    get("/api/live_split/{strategy}/{coin}", Light, |cx, q, a| if PLANS.iter().any(|p| p.id == a[0] && p.hedge()) { ok(split(cx, q, &a[1].to_uppercase())) } else { Resp::error(400, "not a strategy that looks at two exchanges") }),
    get("/api/v2/candles", Light, |cx, q, _| match (q.arg("engine"), q.arg("symbol")) { (Some(e), Some(s)) => ok(of_engine(cx, q, e, &s.to_uppercase())), _ => Resp::error(400, "engine and symbol are needed") }),
    get("/api/tv/quotes", Light, |cx, q, _| ok(quotes(cx, q.arg("exchange").unwrap_or("binance"), q.arg("coins").unwrap_or("")))),
];

/// 시작 시각(초) · [시, 고, 저, 종, 거래량].
type Bar = (i64, [f64; 5]);

/// 몇 개 · 어느 시각(ms) 앞에서. 안 적으면 가장 새 500개.
fn span(q: &Req) -> Res<(usize, Option<i64>)> {
    let before = q.arg("before_ms").map(|b| b.parse().map_err(|_| "before_ms is a number")).transpose()?;
    let n = q.arg("limit").map(|n| n.parse().map_err(|_| "limit is a number")).transpose()?;
    Ok((n.unwrap_or(500).clamp(1, 1000), before))
}
/// 봉이 하나도 없는 것은 과거 쪽을 물을 때만 '더 없음'이다. 처음 여는 차트가 비면 까닭을 적어 오류로.
pub fn bars(cx: &Ctx, ex: &str, sym: &str, tf: &str, (n, before): (usize, Option<i64>)) -> Res<Vec<Bar>> {
    let b = if ex == "equity" { stock(cx, sym, tf, n, before)? } else { coin(cx, ex, sym, tf, n, before)? };
    if b.is_empty() && before.is_none() { Err(format!("no {sym} {tf} bars ({ex})")) } else { Ok(b) }
}
fn coin(cx: &Ctx, ex: &str, sym: &str, tf: &str, n: usize, before: Option<i64>) -> Res<Vec<Bar>> {
    let at = by_chart_name(ex).ok_or("unknown exchange")?;
    if !plain(sym, b"", 20) { return Err("odd symbol name".into()) }
    if !has_tf(at, tf) { return Err(format!("{ex} does not give this bar interval")) }
    let (n, before) = (n.to_string(), before.map(|b| b.to_string()));
    let mut ask = vec![("venue", ex), ("kind", "klines"), ("symbol", sym), ("tf", tf), ("limit", &n[..])];
    ask.extend(before.as_deref().map(|b| ("before_ms", b)));
    let v = |x: &Value, i: usize| x[i].as_f64();
    let l: Vec<Bar> = cx.md("/pass", 20, &ask)?["candles"].as_array().and_then(|l| l.iter().map(|x| Some((x[0].as_i64()? / 1000, [v(x, 1)?, v(x, 2)?, v(x, 3)?, v(x, 4)?, v(x, 5)?]))).collect()).ok_or("market data service: unknown answer")?;
    // 개수가 모자란 것은 상장 전이라 정상이다. 값과 차례는 200 이어도 확인한다
    let odd = |b: &Bar| { let [o, h, lo, c, v] = b.1; lo <= 0.0 || h < o.max(c) || lo > o.min(c) || v < 0.0 };
    match l.iter().find(|b| odd(b)).or_else(|| l.windows(2).find(|w| w[0].0 >= w[1].0).map(|w| &w[1])) { Some(b) => Err(format!("market data service: {sym} {tf} odd bar {}", stamp(b.0 as f64))), None => Ok(l) }
}
fn stock(cx: &Ctx, sym: &str, tf: &str, n: usize, before: Option<i64>) -> Res<Vec<Bar>> {
    if !plain(sym, b".-", 20) { return Err("odd symbol name".into()) }
    if !["1d", "1w"].contains(&tf) { return Err("stocks have daily and weekly bars only".into()) }
    let p = cx.root.join(format!("data/ohlcv/{sym}_1d.parquet"));
    if !p.exists() { return Err(format!("{sym} has no daily bar file")) }
    let mut out: Vec<Bar> = vec![];
    // Yahoo's daily bars really hold rounding of adjusted prices and zeros on days without trading → bars with a crossed high and low are shown as they are
    for c in read_candles(&p).map_err(|e| { eprintln!("{e}"); format!("could not read the daily bar file of {sym}") })? {
        let d = c.t as i64 / 86_400;
        let t = if tf == "1w" { (d + 3) / 7 * 7 - 3 } else { d } * 86_400;      // 주봉의 시각은 월요일(1970-01-01 은 목요일)
        match out.last_mut() {
            Some((at, b)) if *at == t => *b = [b[0], b[1].max(c.high), b[2].min(c.low), c.close, b[4] + c.volume],
            _ => out.push((t, [c.open, c.high, c.low, c.close, c.volume])),
        }
    }
    out.retain(|b| before.is_none_or(|t| b.0 * 1000 < t));
    Ok(out.split_off(out.len().saturating_sub(n)))
}

fn row(t: Value, b: &Bar) -> Value { json!({"t": t, "o": b.1[0], "h": b.1[1], "l": b.1[2], "c": b.1[3], "v": b.1[4]}) }
/// 차트 화면은 글자 시각, 엔진 화면과 관제판은 초.
fn texts(l: &[Bar]) -> Value { l.iter().map(|b| row(json!(stamp(b.0 as f64)), b)).collect() }
pub fn secs(l: &[Bar]) -> Value { l.iter().map(|b| row(json!(b.0), b)).collect() }

fn chart(cx: &Ctx, q: &Req, sym: &str, tf: &str) -> Resp {
    let (sym, tf, ex) = (sym.to_uppercase(), q.arg("interval").filter(|t| !t.is_empty()).unwrap_or(tf), q.arg("exchange").unwrap_or("binance"));
    // 화면이 그림을 이 이름으로 저장한다 — 바꾸면 그려 둔 것이 안 보인다
    let name = by_chart_name(ex).map_or(sym.clone(), |p| p.id().name(&sym));      // "equity" = the daily files
    ok(span(q).and_then(|s| bars(cx, ex, &sym, tf, s)).map(|b| json!({"symbol": name, "interval": tf, "ohlcv": texts(&b)})))
}
fn live(cx: &Ctx, q: &Req, a: &[&str]) -> Resp { chart(cx, q, a[1], PLANS.iter().find(|p| p.id == a[0]).map_or("1d", |p| p.interval)) }

fn of_engine(cx: &Ctx, q: &Req, e: &str, sym: &str) -> Res<Value> {
    let aux = led::roster(cx, &led::main_db(cx)?)?.iter().any(|s| s.aux && s.engine == e);
    let (ex, tf) = if aux { ("equity", "1d") } else { (strategy::venue(e), strategy::tf(e)) };
    Ok(json!({"tf": tf, "exchange": ex, "candles": secs(&bars(cx, ex, sym, tf, span(q)?)?)}))
}

/// 두 거래소의 일봉과 그 차이(김프 %). 환율은 전략이 그 봉에서 쓰는 것과 같은 표 — 표가 시작하기 전의 봉은 김프를 셈하지 않는다.
fn split(cx: &Ctx, q: &Req, sym: &str) -> Res<Value> {
    let day = |f: &str| read_daily(&cx.root.join(format!("data/fx/{f}.parquet"))).map_err(|e| { eprintln!("{e}"); "could not read the exchange rate file".to_string() });
    let fx = FxTable { naver: day("NAVER_USDKRW_1d")?, yahoo: day("KRW_X_1d")? };
    let s = span(q)?;
    let two = each(&["upbit", "binance"], |ex| bars(cx, ex, sym, "1d", s)).into_iter().collect::<Res<Vec<_>>>()?;
    let usd: HashMap<i64, f64> = two[1].iter().map(|b| (b.0, b.1[3])).collect();
    let gap: Vec<Value> = two[0].iter().filter_map(|b| { let krw = usd.get(&b.0)? * fx.at(b.0 * 1_000_000)?; Some(json!({"t": stamp(b.0 as f64), "kimp": round((b.1[3] / krw - 1.0) * 100.0, 3)})) }).collect();
    let mut out = json!({"fx_rate": fx.at((cx.now() * 1e6) as i64), "upbit": {"ohlcv": texts(&two[0])}, "binance": {"ohlcv": texts(&two[1])}, "kimp_series": gap});
    // 날짜 = 1970-01-01 부터 센 날. 연휴에도 이레는 안 넘는다
    let last = fx.naver.last().into_iter().chain(fx.yahoo.last()).map(|x| x.0).max();
    if last.is_none_or(|d| cx.now() / 86_400.0 - d as f64 > 7.0) { out["kimp_error"] = json!(match last { Some(d) => format!("the exchange rate stopped at {} — kimp after that is counted at the old rate", &stamp(d as f64 * 86_400.0)[..10]), None => "the exchange rate file is empty".into() }) }
    else if gap.is_empty() && !two[0].is_empty() { out["kimp_error"] = json!("no common day, or no exchange rate for it") }
    Ok(out)
}

/// 지금가와 하루 변동. 못 받은 종목은 줄이 빠지고 까닭이 errors 에 남는다. 하나도 못 받으면 오류.
fn quotes(cx: &Ctx, ex: &str, coins: &str) -> Res<Value> {
    let l: Vec<String> = coins.split(',').map(|c| c.trim().to_uppercase()).filter(|c| !c.is_empty()).take(50).collect();
    let got = each(&l, |c| -> Res<Value> {
        let (px, chg) = if ex == "equity" {
            let b = stock(cx, c, "1d", 2, None)?;
            let [a, z] = &b[..] else { return Err(format!("too few daily bars of {c}")) };
            (json!(z.1[3]), z.1[3] / a.1[3] * 100.0 - 100.0)
        } else {
            if !plain(c, b"", 20) { return Err("odd symbol name".into()) }
            let d = cx.md("/pass", 10, &[("venue", ex), ("kind", "ticker24"), ("symbol", c)])?;
            (d["price"].clone(), d["chg_pct"].as_f64().ok_or("market data service: unknown answer")?)
        };
        if px.as_f64().is_none_or(|p| p <= 0.0) { return Err("odd price".into()) }
        Ok(json!({"coin": c, "price": px, "chg_pct": round(chg, 2)}))
    });
    let bad: serde_json::Map<String, Value> = l.iter().zip(&got).filter_map(|(c, g)| Some((c.clone(), json!(g.as_ref().err()?)))).collect();
    let good: Vec<Value> = got.into_iter().flatten().collect();      // 실패는 위의 bad 에 있다
    if let Some(e) = bad.values().next().filter(|_| good.is_empty()) { return Err(e.as_str().unwrap_or("?").into()) }
    Ok(if bad.is_empty() { json!({"quotes": good}) } else { json!({"quotes": good, "errors": bad}) })
}
