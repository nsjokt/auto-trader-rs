//! 관제판 — 칸 하나 = 함수 하나 = GET /api/v2/board/{칸}. 화면은 칸마다 따로 부른다 → 하나가 실패해도 나머지는 나온다.
//! 값은 원장·시세 서비스·매매 프로그램 상태 파일의 실제 값만. 없는 값은 null 과 까닭. 전부 읽기 전용.
use crate::calc::{board as calc, comma, engine, judge as calc_judge, reasons, round};
use crate::ctx::{each, files, json_file, name, stamp, told, Ctx};
use crate::ledger::{self as led, arr, at_z, first, has, one, rows, side, Seat, JUDGES, REAL, SINCE};
use crate::read_bars;
use crate::route::{get, Route, Weight::Light};
use at_data::{venue::us, httpd::{Req, Resp}};
use at_runtime::{data::Res, perp::HEDGE_SHORT_MAX_LEVERAGE};
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const ROUTES: &[Route] = &[get("/api/v2/board/{panel}", Light, board)];

const WATCH: [&str; 8] = ["BTC", "ETH", "SOL", "XRP", "ZEC", "HYPE", "TRX", "ATOM"];
const HEAT: [&str; 16] = ["BTC", "ETH", "SOL", "XRP", "BNB", "DOGE", "ADA", "TRX", "LINK", "AVAX", "LTC", "BCH", "ZEC", "XMR", "UNI", "NEAR"];
const CORR: [&str; 6] = ["BTC", "ETH", "SOL", "XRP", "ADA", "ATOM"];
const SPOT: [&str; 3] = ["BTC", "ETH", "SOL"];                     // 현물 일봉이 저장된 것, 나머지는 무기한
const TFS: [&str; 6] = ["5m", "15m", "1h", "2h", "4h", "1d"];
pub(crate) const ON_WATCH: [&str; 2] = ["running", "covering"];                // 손절·청산을 보고 있는 상태(대신 감시 = 둘째 프로그램, 새 진입 없음)
const DAY: f64 = 86_400.0;

/// 화면에서 고른 값. 안 고른 것은 기본.
struct Pick { coin: String, tf: String, watch: Option<Vec<String>>, heat: Option<Vec<String>> }
type Panel = (&'static str, f64, &'static [&'static str], fn(&Ctx, &Pick) -> Res<Value>);
/// 칸 이름 · 기억하는 초 · 고를 수 있는 값 · 함수.
const PANELS: &[Panel] = &[
    ("top", 5.0, &[], top), ("market", 20.0, &["watch", "heat"], market), ("manual", 3.0, &[], |cx, _| manual(cx)), ("book", 0.8, &["coin"], book), ("tape", 1.8, &["coin"], tape), ("candles", 10.0, &["coin", "tf"], candles), ("marks", 15.0, &["coin"], marks),
    ("universe", 60.0, &[], |cx, _| universe(cx)), ("why", 10.0, &[], why), ("flow", 10.0, &[], flow), ("leadlag", 60.0, &[], leadlag), ("hours", 1800.0, &[], hours), ("positions", 15.0, &[], |cx, _| positions(cx)), ("risk", 15.0, &[], risk),
    ("corr", 3600.0, &[], corr), ("regime", 900.0, &[], |cx, _| calc::regime(&daily(cx, "BTC", 111)?)), ("upprob", 3600.0, &[], |cx, _| calc::upprob(&daily(cx, "BTC", 3000)?)), ("sentiment", 1800.0, &[], sentiment),
    ("calendar", 1800.0, &[], calendar), ("pnl", 60.0, &[], pnl), ("montecarlo", 900.0, &[], montecarlo), ("llm", 60.0, &[], llm), ("journal", 30.0, &[], journal), ("daily", 30.0, &[], day_sum), ("syslog", 15.0, &[], syslog),
    ("checklist", 60.0, &[], checklist), ("programs", 15.0, &[], programs), ("safety", 30.0, &[], safety), ("brief", 60.0, &[], brief),
];

/// The names of all home panels.
pub fn panels() -> impl Iterator<Item = &'static str> { PANELS.iter().map(|p| p.0) }
fn board(cx: &Ctx, q: &Req, a: &[&str]) -> Resp {
    let Some((panel, ttl, keys, make)) = PANELS.iter().find(|p| p.0 == a[0]) else { return Resp::error(404, "unknown_panel") };
    let mut pick = Pick { coin: "SOL".into(), tf: "2h".into(), watch: None, heat: None };
    let mut key = format!("board {panel}");
    for k in *keys {
        let Some(v) = q.arg(k) else { continue };
        if *k == "tf" {
            if !TFS.contains(&v) { return Resp::error(400, "a bar interval that cannot be picked") }
            pick.tf = v.into();
            key += &format!(" {v}");
            continue;
        }
        // 목록 밖 종목을 시세 서비스에 물으면 그 자리에서 등록돼 과거 봉을 받기 시작한다 — 고른 값은 전부 목록으로 거른다
        let coins = match universe(cx) { Ok(u) => texts(&u["coins"]), Err(e) => return Resp::error(503, &e) };
        if *k == "coin" {
            if !coins.iter().any(|c| c == v) { return Resp::error(400, "a symbol that cannot be picked — only those the market data service collects") }
            pick.coin = v.into();
            key += &format!(" {v}");
        } else {
            let mut seen = HashSet::new();
            let l: Vec<String> = v.split(',').filter(|c| coins.iter().any(|x| x == c) && seen.insert(c.to_string())).map(String::from).collect();      // 목록에서 빠진 종목은 그 줄만 뺀다
            key += &format!(" {k}={}", l.join(","));
            if *k == "watch" { pick.watch = Some(l) } else { pick.heat = Some(l) }
        }
    }
    match cx.memo.get(cx, &key, *ttl, || { let mut d = make(cx, &pick)?; d["as_of"] = json!(z(cx.now())); Ok(d) }) { Ok(d) => Resp::json(200, &d), Err(e) => { eprintln!("board {panel}: {e}"); Resp::error(503, &e) } }
}

fn z(t: f64) -> String { stamp(t) + "Z" }
fn texts(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect() }
fn num(c: &Connection, sql: &str, args: impl rusqlite::Params) -> Res<f64> { Ok(one(c, sql, args)?.as_f64().unwrap_or(0.0)) }      // 합·최대가 NULL = 맞는 줄이 없음. 금액 열은 모두 NOT NULL 이다
fn count(v: &Value) -> usize { v.as_array().map_or(0, Vec::len) }
fn seats(cx: &Ctx) -> Res<Vec<Seat>> { led::roster(cx, &led::main_db(cx)?) }

// ── 시세 ──
fn universe(cx: &Ctx) -> Res<Value> {
    cx.memo.get(cx, "universe", 300.0, || {
        let (mut coins, mut okx) = (BTreeSet::new(), BTreeSet::new());
        for x in cx.md("/status", 5, &[])?.as_array().ok_or("market data service: unknown answer")? {
            if x["auto"] == true { continue }      // 누가 한 번 물어 자동 등록된 것
            let Some((venue, c)) = x["inst_id"].as_str().and_then(|i| i.strip_suffix("USDT.PERP")?.split_once(':')) else { continue };
            if venue == "BINANCE" && x["tf"] == "1d" { coins.insert(c.to_string()); }
            if venue == "OKX" { okx.insert(c.to_string()); }
        }
        if coins.is_empty() { return Err("market data service: collects no symbol at all".into()) }
        let of = |l: &[&str]| l.iter().filter(|c| coins.contains(**c)).map(|c| c.to_string()).collect::<Vec<_>>();
        Ok(json!({"watch": of(&WATCH), "heat": of(&HEAT), "okx": okx.intersection(&coins).collect::<Vec<_>>(), "tfs": TFS, "coins": coins}))
    })
}
/// 그 종목의 무기한을 볼 거래소: coins whose OKX perps are collected (an engine trades there) → OKX, the rest Binance.
fn venue(cx: &Ctx, coin: &str) -> Res<&'static str> { Ok(if texts(&universe(cx)?["okx"]).iter().any(|c| c == coin) { "OKX" } else { "BINANCE" }) }
fn inst(c: &str) -> String { format!("BINANCE:{c}USDT.{}", if SPOT.contains(&c) { "SPOT" } else { "PERP" }) }
/// 확정 봉의 (시작 ms, 종가). 200 으로 온 답도 확인한다: 시각 차례 · 0 보다 큰 값 · 끝 봉이 지금 것인가(옛 봉으로 센 상관·국면을 지금 것처럼 보이지 않게).
fn closes(cx: &Ctx, inst: &str, tf: &str, n: usize) -> Res<Vec<(i64, f64)>> {
    let b: Vec<(i64, f64)> = cx.md("/bars", 15, &[("inst_id", inst), ("tf", tf), ("n", &n.to_string())])?["bars"].as_array().and_then(|b| b.iter().map(|x| Some((x[0].as_i64()?, x[4].as_f64()?))).collect()).ok_or("market data service: unknown answer")?;
    let last = b.last().ok_or_else(|| format!("market data service: no {inst} {tf} bars"))?.0 as f64 / 1000.0;
    if b.windows(2).any(|w| w[0].0 >= w[1].0) || b.iter().any(|x| x.1 <= 0.0) { return Err(format!("market data service: {inst} {tf} bars are odd (order of times, or values)")) }
    let step = match tf { "1m" => 60.0, "1h" => 3600.0, _ => DAY };
    // a final bar ends one interval after its start and the next one comes one interval later. One more interval (10 minutes for 1-minute bars) is waited for
    if cx.now() - last > 2.0 * step + f64::max(step, 600.0) { return Err(format!("market data service: {inst} {tf} bars stopped at {}", z(last))) }
    Ok(b)
}
fn daily(cx: &Ctx, c: &str, n: usize) -> Res<Vec<(i64, f64)>> { closes(cx, &inst(c), "1d", n) }

fn market(cx: &Ctx, p: &Pick) -> Res<Value> {
    let u = universe(cx)?;
    let (watch, heat) = (p.watch.clone().unwrap_or(texts(&u["watch"])), p.heat.clone().unwrap_or(texts(&u["heat"])));
    let all: Vec<&String> = watch.iter().chain(&heat).collect::<BTreeSet<_>>().into_iter().collect();
    let got: BTreeMap<&String, Value> = all.iter().copied().zip(each(&all, |c| {
        daily(cx, c, 31).and_then(|d| calc::quote(&d, cx.price(&inst(c))?)).unwrap_or_else(|e| json!({"px": null, "chg": null, "line": [], "error": e}))      // 종목 하나 실패 = 그 줄만 비우고 까닭
    })).collect();
    if let Some(e) = got.values().next().filter(|_| got.values().all(|v| v["px"].is_null())) { return Err(e["error"].as_str().unwrap_or("?").into()) }      // 다 지운 목록은 실패가 아니다
    Ok(json!({"watch": watch.iter().map(|c| { let mut v = got[c].clone(); v["coin"] = json!(c); v }).collect::<Vec<_>>(), "heat": heat.iter().map(|c| { let mut v = json!({"coin": c, "chg": got[c]["chg"]}); if !got[c]["error"].is_null() { v["error"] = got[c]["error"].clone() } v }).collect::<Vec<_>>()}))
}
fn book(cx: &Ctx, p: &Pick) -> Res<Value> {
    let v = venue(cx, &p.coin)?;
    let b = cx.md("/book", 5, &[("inst_id", &format!("{v}:{}USDT.PERP", p.coin)), ("depth", "20")])?;
    let top = |k: &str| b[k].as_array().filter(|a| !a.is_empty()).map(|a| a[..a.len().min(7)].to_vec()).ok_or("market data service: the order book is empty");
    Ok(json!({"coin": p.coin, "venue": v, "bids": top("bids")?, "asks": top("asks")?}))
}
/// 방금 거래소에서 체결된 것(남의 거래 포함) — 보여 주기만 한다, 쓰는 전략 없음.
fn tape(cx: &Ctx, p: &Pick) -> Res<Value> {
    let v = venue(cx, &p.coin)?;
    let t = cx.md("/trades", 5, &[("inst_id", &format!("{v}:{}USDT.PERP", p.coin)), ("n", "100")])?["trades"].take();
    if !t.is_array() { return Err("market data service: unknown answer".into()) }
    Ok(json!({"coin": p.coin, "venue": v, "trades": t}))
}
/// 호가·체결과 같은 거래소의 무기한 봉(현물 봉이면 호가와 값이 어긋나 보인다). 마지막 봉은 아직 안 끝났다.
fn candles(cx: &Ctx, p: &Pick) -> Res<Value> {
    let v = venue(cx, &p.coin)?;
    let b = read_bars::bars(cx, if v == "OKX" { "okx_perp" } else { "binance_perp" }, &p.coin, &p.tf, (300, None))?;
    Ok(json!({"coin": p.coin, "venue": v, "tf": p.tf, "candles": read_bars::secs(&b)}))
}
fn leadlag(cx: &Ctx, _: &Pick) -> Res<Value> { Ok(calc::leadlag(&closes(cx, &inst("BTC"), "1m", 1441)?, &closes(cx, &inst("ETH"), "1m", 1441)?)) }
fn hours(cx: &Ctx, _: &Pick) -> Res<Value> { calc::hours(&closes(cx, &inst("BTC"), "1h", 721)?) }
fn corr(cx: &Ctx, _: &Pick) -> Res<Value> {
    let all = each(&CORR, |c| daily(cx, c, 31)).into_iter().collect::<Res<Vec<_>>>()?;
    calc::corr(&CORR.iter().zip(&all).map(|(c, v)| (*c, &v[..])).collect::<Vec<_>>())
}
fn sentiment(cx: &Ctx, _: &Pick) -> Res<Value> {
    let d = (cx.web)("https://api.alternative.me/fng/?limit=1&format=json", 10).map_err(|e| format!("fear & greed index: {e}"))?;
    let (d, word) = (&d["data"][0], d["data"][0]["value_classification"].as_str().unwrap_or(""));
    // changes once a day
    let at = d["timestamp"].as_str().and_then(|t| t.parse::<f64>().ok()).ok_or("fear & greed index: unknown answer")?;
    if cx.now() - at > 3.0 * DAY { return Err(format!("the fear & greed index stopped at {}", &z(at)[..10])) }
    let label = match word { "Extreme Fear" => "extreme fear", "Fear" => "fear", "Neutral" => "neutral", "Greed" => "greed", "Extreme Greed" => "extreme greed", x => x };
    Ok(json!({"value": d["value"].as_str().and_then(|v| v.parse::<i64>().ok()).ok_or("fear & greed index: unknown answer")?, "label": label}))
}

// ── events ──
/// FRED release name (exact match only) · importance · text on the screen.
const RELEASES: [(&str, &str, &str); 6] = [("Consumer Price Index", "high", "US consumer prices"), ("Employment Situation", "high", "US jobs report"), ("Gross Domestic Product", "high", "US GDP release"),
    ("Personal Income and Outlays", "high", "US personal income and spending"), ("Producer Price Index", "medium", "US producer prices"), ("Advance Monthly Sales for Retail and Food Services", "medium", "US retail sales")];
/// The answer came, only the dates of the release we look for are not in it yet (12-28: FRED posts the new year's dates late) — not the same as no answer.
const NOT_YET: &str = "the source has no dates yet";
/// 앞으로 2주(한국 날짜)의 경제 발표·직접 적어 둔 일정·미국장 휴장. 매매에는 쓰지 않는다.
fn calendar(cx: &Ctx, _: &Pick) -> Res<Value> {
    let today = ((cx.now() + 9.0 * 3600.0) / DAY).floor() as i64;
    let (from, to) = (us::iso(today), us::iso(today + 14));
    // neither a missing answer nor 'no dates yet' is remembered — asked again soon
    let fred = if cx.fred_key.is_empty() { Err("no key".into()) } else { cx.memo.get(cx, &format!("fred {from}"), 21_600.0, || {
        let d = (cx.web)(&format!("https://api.stlouisfed.org/fred/releases/dates?api_key={}&file_type=json&realtime_start={from}&realtime_end={to}&include_release_dates_with_no_data=true&sort_order=asc&limit=1000", cx.fred_key), 10)?;
        let all = d["release_dates"].as_array().ok_or("unknown answer")?;
        if all.is_empty() || d["count"].as_u64().is_some_and(|n| n > all.len() as u64) { return Err(format!("the answer is short ({} rows)", all.len())) }      // US releases come to more than a hundred rows in two weeks
        let l: Vec<Value> = all.iter().filter_map(|r| { let k = RELEASES.iter().find(|k| r["release_name"] == k.0)?; Some(json!({"date": r["date"], "title": k.2, "importance": k.1, "category": "macro"})) }).collect();
        if l.is_empty() { Err(NOT_YET.into()) } else { Ok(json!(l)) }
    }) };
    if let Some(e) = fred.as_ref().err().filter(|e| *e != NOT_YET) { eprintln!("FRED release dates: {e}") }
    let mut out = json!({"macro": fred.is_ok()});
    if let Some(e) = fred.as_ref().err().filter(|e| *e != NOT_YET) { out["macro_error"] = json!(e) }
    let own = at_runtime::yaml::read(&cx.root.join("config/market_events.yaml")).map_err(|e| { eprintln!("{e}"); "could not read config/market_events.yaml".to_string() }).and_then(|v| v["events"].as_array().cloned().ok_or("config/market_events.yaml has no list of events".into()));
    let own = told(&mut out, "own_error", own).unwrap_or_default();
    let shape = |e: &'_ Value| Some((e["date"].as_str()?.to_string(), e["category"].as_str().filter(|c| ["macro", "coin", "stock"].contains(c))?.to_string(), e["title"].as_str().filter(|t| !t.is_empty())?.to_string()));
    let odd = own.iter().filter(|e| shape(e).is_none()).count();
    if odd > 0 { out["own_error"] = json!(format!("could not read {odd} rows of the written events (check date, kind and title)")) }
    let mut seen = HashSet::new();
    let mut ev: Vec<(String, usize, String, String, Value)> = own.iter().chain(fred.iter().flat_map(|f| f.as_array().unwrap())).filter_map(|e| {
        let (date, cat, title) = shape(e)?;
        if !(from.as_str()..=to.as_str()).contains(&&date[..]) || !seen.insert((date.clone(), cat.clone(), title.to_lowercase(), e["symbol"].as_str().unwrap_or("").to_uppercase())) { return None }
        let imp = ["high", "medium", "low"].iter().position(|i| e["importance"] == *i).unwrap_or(1);
        Some((date.clone(), imp, cat, title.clone(), json!({"date": date, "title": title, "importance": (["high", "medium", "low"][imp])})))
    }).collect();
    let d0 = (cx.now() / DAY).floor() as i64;
    ev.extend((d0..d0 + 15).filter(|d| (d + 3).rem_euclid(7) < 5).filter_map(|d| {      // 1970-01-01 = 목요일
        let title = match us::session(d) { None => "US market closed", Some((o, c)) if c - o < 6 * 3_600_000 => "US market closes early", _ => return None };
        Some((us::iso(d), 9, String::new(), title.into(), json!({"date": us::iso(d), "title": title, "importance": null})))
    }));
    ev.sort_by(|a, b| (&a.0, a.1, &a.2, &a.3).cmp(&(&b.0, b.1, &b.2, &b.3)));
    out["events"] = ev.into_iter().map(|e| e.4).collect();
    Ok(out)
}

// ── top row · manual orders ──
fn bad_state(d: &Value) -> Option<Value> { if !d["fault"].is_null() { Some(d["fault"].clone()) } else if d["stale"] == true { Some(json!("status stopped")) } else if d["state"] != "running" { Some(d["state"].clone()) } else { None } }

fn top(cx: &Ctx, _: &Pick) -> Res<Value> {
    let (c, st, (specs, lost)) = (led::main_db(cx)?, led::status(cx)?, led::specs(cx));
    let seats = led::roster(cx, &c)?;
    let mut bad: Vec<Value> = st.iter().filter_map(|(e, d)| Some(json!({"engine": e, "label": led::label_of(&seats, e), "why": bad_state(d)?}))).collect();
    bad.extend(specs.keys().filter(|e| !st.contains_key(*e)).map(|e| (e, "no status file")).chain(lost.iter().map(|e| (e, "could not read the spec"))).map(|(e, w)| json!({"engine": e, "label": led::label_of(&seats, e), "why": w})));
    let (why, lost) = manual_watch(cx);
    if let Some(w) = why { bad.push(json!({"engine": "manual", "label": "manual paper orders", "why": w})) }
    let mut unknown = led::unknown_orders(&c, |e| st.get(e).is_some_and(|d| d["stale"] == false))?;
    unknown.extend(lost);
    // 주식 전략 하나라도 모르면 합도 모른다 — 아는 것만 더한 자본은 돈이 줄어든 것처럼 보인다
    let mut out = json!({});
    let eq = seats.iter().filter(|s| s.aux).map(|s| st.get(&s.engine).and_then(|d| Some((d["engine_capital"].as_f64()?, d["open"].as_array()?.len()))).ok_or_else(|| format!("stock capital unknown: {}", s.label))).collect::<Res<Vec<_>>>();
    let eq = told(&mut out, "equity_error", eq);
    let cap = told(&mut out, "coin_error", led::capital(cx, &c)).map(|v| round(v, 2));
    let state = if has(&c, "risk_state")? { one(&c, "SELECT trading_state FROM risk_state WHERE id = 1", [])? } else { Value::Null };      // 줄이 없으면 한 번도 멈춘 적이 없다 = ACTIVE
    let v = json!({"engines": st.len(), "bad": bad, "coin_usd": cap, "equity_usd": eq.as_ref().filter(|l| !l.is_empty()).map(|l| round(l.iter().map(|x| x.0).sum(), 2)), "open_coin": one(&c, "SELECT COUNT(*) FROM open_positions", [])?,
        "open_equity": eq.map(|l| l.iter().map(|x| x.1).sum::<usize>()), "blocked_24h": one(&c, "SELECT COUNT(*) FROM risk_blocks WHERE blocked_at >= ?", [cx.ago(DAY)])?, "unknown_orders": unknown,
        "trading": {"trading_state": state.as_str().unwrap_or("ACTIVE")}, "at": z(cx.now())});
    out.as_object_mut().unwrap().extend(v.as_object().unwrap().clone());
    Ok(out)
}

pub(crate) fn manual_file(cx: &Ctx, f: &str) -> PathBuf { cx.root.join("data/manual").join(f) }
/// The spec the manual order engine starts with (symbols, starting amount, wallet name).
pub(crate) fn manual_spec(cx: &Ctx) -> Res<Value> { json_file(&manual_file(cx, "manual.spec.json"))?.filter(|s| s["insts"].is_object()).ok_or("no spec for manual orders".into()) }
/// 상태 파일이 있는데 못 읽으면 error 가 붙는다(state = null, stale = true).
pub(crate) fn manual_engine(cx: &Ctx) -> Value {
    let mut out = json!({});
    let d = led::aged(cx, told(&mut out, "error", json_file(&manual_file(cx, "manual.status.json"))).flatten().unwrap_or(json!({})));
    out.as_object_mut().unwrap().extend(json!({"state": d["state"], "fault": d["fault"], "stale": d["stale"], "block": d["entry_block"], "no_px_s": first(&d, &["px_bad"]).as_f64().map(|t| (cx.now() - t).round()), "open": count(&d["open"])}).as_object().unwrap().clone());
    out
}
/// 보유가 있는데 엔진이 멈췄거나 가격을 못 받으면 그 까닭(멈추면 손절 감시도 멈춘다 — 대신 봐 주는 프로그램이 없다) + 결과를 모르는 주문.
fn manual_watch(cx: &Ctx) -> (Option<String>, Vec<Value>) {
    let me = manual_engine(cx);
    // 보유는 원장에서 센다: 마지막 보유의 청산 저장이 실패하면 보유가 남았는데 상태 파일의 목록은 비어 있다
    let book = || -> Res<(f64, Vec<Value>)> {
        let Some(c) = led::open(&manual_file(cx, "trades.db"), 1.0)? else { return Ok((0.0, vec![])) };
        Ok((if has(&c, "open_positions")? { num(&c, "SELECT COUNT(*) FROM open_positions", [])? } else { 0.0 }, led::unknown_orders(&c, |_| me["stale"] == false)?))
    };
    let (held, lost, unread) = match book() { Ok((n, l)) => (n, l, None), Err(_) => (1.0, vec![], Some("unknown whether anything is held (could not read the manual order ledger)")) };      // when unreadable, a holding is assumed
    if held == 0.0 { return (None, lost) }
    let down = me["stale"] == true || !ON_WATCH.iter().any(|s| me["state"] == *s);
    let why: Vec<&str> = [unread, me["error"].as_str(), down.then_some("the engine is stopped — the stops are not watched"), (!down && me["no_px_s"].as_f64() >= Some(60.0)).then_some("some holdings have no quote or order book — their stops do not work"), me["fault"].as_str()].into_iter().flatten().collect();
    ((!why.is_empty()).then(|| why.join(" · ")), lost)
}

/// 그 종목의 최소 주문 금액(달러) = 거래소 하한과 우리 하한 $5 중 큰 쪽. 하한을 모르거나 수량 단위 때문에 더 커야 하는 경우는 엔진이 거절하며 까닭을 적는다.
pub(crate) fn min_usd(spec: &Value, coin: &str) -> f64 { spec["perps"][spec["insts"][coin]["symbol"].as_str().unwrap_or("")]["min_cost"].as_f64().unwrap_or(0.0).max(5.0) }
pub(crate) fn manual(cx: &Ctx) -> Res<Value> {
    let mut lost = json!({});
    let spec = told(&mut lost, "spec_error", manual_spec(cx)).unwrap_or(json!({}));
    let insts = spec["insts"].as_object().cloned().unwrap_or_default();
    let min: Map<String, Value> = insts.keys().map(|c| (c.clone(), json!(min_usd(&spec, c)))).collect();
    let mut out = json!({"start": spec["seed_usd"], "coins": insts.keys().collect::<Vec<_>>(), "min_usd": min, "engine": manual_engine(cx), "cash": spec["seed_usd"], "realized": 0.0, "positions": [], "requests": [], "trades": []});
    out.as_object_mut().unwrap().extend(lost.as_object().unwrap().clone());
    let Some(c) = led::open(&manual_file(cx, "trades.db"), 5.0)? else { return Ok(out) };
    if has(&c, "open_positions")? {
        let l = rows(&c, "SELECT position_id AS id, size_usd, engine_state FROM open_positions ORDER BY rowid", [])?;
        out["positions"] = each(&l, |r| {
            let s = led::meta(&r["engine_state"]);
            let (entry, qty, long) = (s["entry_price"].as_f64().filter(|x| *x > 0.0), s["quantity"].as_f64(), s["side"] == "long");
            let usd = entry.zip(qty).map(|(e, q)| e * q).or(r["size_usd"].as_f64()).unwrap_or(0.0);      // size_usd 는 NOT NULL
            let id = s["coin"].as_str().and_then(|c| insts.get(c)).unwrap_or(&s["inst"])["id"].clone();      // 목록에서 빠진 종목의 보유는 연 때의 것으로
            let mut p = json!({});
            let px = told(&mut p, "price_error", id.as_str().ok_or("could not read which symbol it is".into()).and_then(|i| cx.price(i)));
            let pnl = px.zip(entry).map(|(p, e)| round(round((p / e - 1.0) * if long { 100.0 } else { -100.0 }, 2) / 100.0 * usd, 2));
            p.as_object_mut().unwrap().extend(json!({"id": r["id"], "symbol": s["coin"], "side": s["side"], "entry_price": s["entry_price"], "stop": s["sl_price"], "size_usd": usd, "last_price": px, "unrealized_usd": pnl}).as_object().unwrap().clone());
            if let Some(e) = s.get("error") { p["error"] = e.clone() }
            p
        }).into();
    }
    if has(&c, "trades")? {
        out["realized"] = json!(round(num(&c, "SELECT COALESCE(SUM(pnl_usd), 0) FROM trades", [])?, 2));
        out["trades"] = rows(&c, "SELECT closed_at, symbol, pnl_usd, metadata FROM trades ORDER BY id DESC LIMIT 5", [])?.iter().map(|r| { let m = led::meta(&r["metadata"]); json!({"at": at_z(&r["closed_at"]), "symbol": r["symbol"], "side": m["side"], "reason": m["reason"], "pnl": round(r["pnl_usd"].as_f64().unwrap_or(0.0), 2)}) }).collect();
    }
    if has(&c, "manual_orders")? {
        out["requests"] = rows(&c, "SELECT id, kind, coin, side, usd, state, reason, created_at FROM manual_orders ORDER BY rowid DESC LIMIT 6", [])?.into_iter().map(|mut q| {
            // the engine does not act on a request older than 60 s → without an answer by then it is not left as 'in progress' (with the engine stopped the row stays new for ever)
            if q["state"] == "new" && cx.now() - q["created_at"].as_f64().unwrap_or(0.0) > 60.0 { q["state"] = json!("stale"); q["reason"] = json!("No answer from the engine in 60 seconds. The request may not have been carried out — check the list of holdings"); }
            Value::Object(q)
        }).collect();
    }
    // 엔진과 같은 규칙: 지갑 파일과 원장 안 사본 중 더 새것
    let key = spec["wallet_key"].as_str().unwrap_or("");
    let paper = led::open(&manual_file(cx, "paper_state.db"), 5.0)?;
    let mut newest = None;
    for (c, table) in [(Some(&c), "wallet_copy"), (paper.as_ref(), "paper_state")] {
        let Some(c) = c else { continue };
        if !has(c, table)? { continue }
        for r in rows(c, &format!("SELECT updated_at, state_json FROM {table} WHERE state_key = ?"), [key])? {
            let at = Some((r["updated_at"].as_str().unwrap_or("").to_string(), led::meta(&r["state_json"])["balances"]["USDT"].as_f64()));
            if at.as_ref().map(|x| &x.0) >= newest.as_ref().map(|x: &(String, Option<f64>)| &x.0) { newest = at }
        }
    }
    // 잔고를 모르면 그 칸만 비운다 — 보유와 '닫기'까지 사라지면 안 된다. 거래가 있었는데 지갑이 없는 것도 시작 금액이 아니다
    let used = count(&out["positions"]) + count(&out["trades"]) > 0;
    let cash = match newest { Some((_, usd)) => usd.map(|v| json!(round(v, 2))).ok_or("could not read the balance of the manual order wallet".to_string()), None if used => Err("no record of the manual order wallet".into()), None => Ok(spec["seed_usd"].clone()) };
    out["cash"] = told(&mut out, "cash_error", cash).unwrap_or(Value::Null);
    Ok(out)
}

// ── 전략 · 주문 · 보유 ──
/// 그 종목에서 우리가 한 방향 거래·수동 모의 주문과 지금 보유 — 차트 표시용. 헤지 다리(김프)는 방향 거래가 아니라 뺀다.
fn marks_in(c: &Connection, coin: &str) -> Res<(Vec<Value>, Vec<Value>)> {
    let t = rows(c, "SELECT engine, opened_at, closed_at, symbol, size_usd, pnl_usd, metadata FROM trades WHERE symbol = ?1 AND trade_type IN ('directional', 'manual') AND closed_at >= ?2 ORDER BY closed_at DESC LIMIT 200", [coin, SINCE])?;
    let p = rows(c, "SELECT engine, position_id, symbol, size_usd, opened_at, engine_state FROM open_positions WHERE symbol = ? AND trade_type IN ('directional', 'manual') ORDER BY opened_at DESC", [coin])?;
    Ok((t.iter().map(engine::trade).collect(), p.iter().map(engine::position).collect()))
}
fn marks(cx: &Ctx, p: &Pick) -> Res<Value> {
    let (mut t, mut pos) = marks_in(&led::main_db(cx)?, &p.coin)?;
    led::exits(cx, &mut pos);
    let mut out = json!({"coin": p.coin});
    // 수동 주문은 원장이 따로다(표가 없으면 아직 주문이 없었던 것). 그쪽만 못 읽으면 전략 표시는 살리고, 못 읽었다고 답에 적는다
    match led::open(&manual_file(cx, "trades.db"), 1.0).and_then(|c| match c { Some(c) if has(&c, "trades")? && has(&c, "open_positions")? => marks_in(&c, &p.coin), _ => Ok((vec![], vec![])) }) {
        Ok((a, b)) => { t.extend(a); pos.extend(b) }
        Err(e) => out["manual_error"] = json!(e),
    }
    t.sort_by(|a, b| b["closed_at"].as_str().cmp(&a["closed_at"].as_str()));
    t.truncate(200);
    out["trades"] = json!(t);
    out["positions"] = json!(pos);
    Ok(out)
}

/// 전략마다 마지막 판단에서 엔진이 실제로 비교한 값. 여기서 지표를 다시 계산하지 않는다.
fn why(cx: &Ctx, _: &Pick) -> Res<Value> {
    let seats = seats(cx)?;
    Ok(json!({"engines": led::status(cx)?.iter().map(|(e, d)| {
        let (total, items) = calc::why(&d["why"]);
        let note = if d["state"].is_null() { Some(d["fault"].as_str().unwrap_or("state unknown")) } else if d["stale"] == true { Some("stopped") } else { match d["state"].as_str() { Some("running") => None, s => Some(s.unwrap_or("state unknown")) } };
        json!({"engine": e, "label": led::label_of(&seats, e), "stale": note.is_some(), "note": note, "judged_at": d["judged_at"].as_f64().map(z), "block": d["entry_block"], "open": count(&d["open"]), "total": total, "items": items})
    }).collect::<Vec<_>>()}))
}

/// 우리 주문의 단계별 시각(최근 것부터)과 전략별 봉 마감 → 판단 끝 초.
fn flow(cx: &Ctx, _: &Pick) -> Res<Value> {
    let (c, st) = (led::main_db(cx)?, led::status(cx)?);
    let seats = led::roster(cx, &c)?;
    let mut orders = if has(&c, "orders")? { rows(&c, "SELECT engine, symbol, side, purpose, state, decided_at, sent_at, filled_at, saved_at FROM orders ORDER BY decided_at DESC, rowid DESC LIMIT 6", [])? } else { vec![] };
    for o in &mut orders {
        let alive = o["engine"].as_str().and_then(|e| st.get(e)).is_some_and(|d| d["stale"] == false);
        let done = ["filled", "rejected", "not_sent", "canceled"].iter().any(|s| o["state"] == *s);
        o.insert("trust".into(), json!(done || alive));      // 끝나지 않은 줄은 살아 있는 엔진 것만 믿는다
        for k in ["decided_at", "sent_at", "filled_at", "saved_at"] { if let Some(t) = o[k].as_str() { o[k] = json!(format!("{}Z", t.trim_end_matches('Z'))) } }      // 소수 초를 남긴다 — 단계 사이가 1초보다 짧다
    }
    let mut lags: Vec<(f64, &String)> = st.iter().filter(|(_, d)| led::live(d)).filter_map(|(e, d)| Some((d["judged_s"].as_f64()?, e))).collect();
    lags.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(json!({"orders": arr(orders), "lags": lags.iter().map(|(s, e)| json!({"engine": e, "label": led::label_of(&seats, e), "s": s})).collect::<Vec<_>>()}))
}

pub(crate) fn positions(cx: &Ctx) -> Res<Value> {
    let c = led::main_db(cx)?;
    let coin = rows(&c, "SELECT symbol, engine, size_usd AS usd FROM open_positions", [])?.into_iter().map(Value::Object).collect();
    let (mut unread, mut seats) = (vec![], vec![]);
    match led::roster(cx, &c) { Ok(s) => seats = s, Err(e) => unread.push(format!("could not read the list of stock strategies ({e})")) }
    let cap = led::capital(cx, &c).unwrap_or_else(|e| { unread.push(format!("coin capital — {e}")); 0.0 });      // with something in unread the shares are left empty → this 0 is shown nowhere
    let wallets: Vec<calc::Wallet> = seats.iter().filter(|s| s.aux).map(|s| calc::Wallet { label: &s.label, state: led::stock_state(s.state.as_ref()) }).collect();
    let held: BTreeSet<&String> = wallets.iter().filter_map(|w| w.state.as_ref().ok()?["shares"].as_object()).flat_map(|s| s.keys()).collect();
    let px = held.into_iter().map(|s| (s.clone(), led::last_close(cx, s))).collect();
    Ok(calc::positions(cap, coin, &wallets, &px, unread))
}

fn risk(cx: &Ctx, _: &Pick) -> Res<Value> {
    let c = led::main_db(cx)?;
    let mut out = json!({});
    let lim = told(&mut out, "limits_error", led::specs(cx).0.into_values().map(|mut s| s["limits"].take()).find(Value::is_object).ok_or("no engine spec with limits written in it".into())).unwrap_or(json!({}));
    let since = cx.ago(30.0 * DAY);
    let (mut liq, mut dark): (Vec<f64>, Vec<String>) = (vec![], vec![]);
    for (e, d) in told(&mut out, "liq_error", led::status(cx)).into_iter().flatten() {
        let l: Vec<Option<f64>> = d["margin"]["positions"].as_array().into_iter().flatten().map(|p| p["liq_distance_pct"].as_f64()).collect();
        if d["stale"] == true || d["margin"]["ok"] == false || l.contains(&None) { dark.push(e) }      // 멈춘 엔진·시세를 못 받은 지갑의 거리는 지금 값이 아니다
        if d["stale"] == false { liq.extend(l.into_iter().flatten()) }
    }
    if !dark.is_empty() { out["liq_error"] = json!(format!("strategies whose distance to liquidation could not be measured: {}", dark.join(", "))) }
    let v = json!({"coin_max": round(num(&c, "SELECT MAX(s) FROM (SELECT SUM(size_usd) AS s FROM open_positions GROUP BY symbol)", [])?, 2), "coin_limit": lim["max_notional_per_coin_usd"],
        "engine_max": num(&c, "SELECT MAX(n) FROM (SELECT COUNT(*) AS n FROM open_positions GROUP BY engine)", [])? as i64, "engine_limit": lim["max_positions_per_strategy"], "orders_limit": lim["max_orders_per_minute"], "liq_nearest_pct": liq.into_iter().min_by(f64::total_cmp),
        "blocks": arr(rows(&c, "SELECT blocked_at || 'Z' AS at, engine, code, reason FROM risk_blocks WHERE blocked_at >= ? ORDER BY blocked_at DESC LIMIT 5", [&since])?), "blocks_30d": one(&c, "SELECT COUNT(*) FROM risk_blocks WHERE blocked_at >= ?", [&since])?});
    out.as_object_mut().unwrap().extend(v.as_object().unwrap().clone());
    Ok(out)
}

// ── 손익 ──
fn pnls(t: &[Map<String, Value>]) -> Vec<f64> { t.iter().map(|x| x["pnl_usd"].as_f64().unwrap_or(0.0)).collect() }      // NOT NULL
fn pnl(cx: &Ctx, _: &Pick) -> Res<Value> {
    let t = led::trades(&led::main_db(cx)?)?;
    let t: Vec<(String, f64)> = t.iter().map(|x| x["closed_at"].as_str().unwrap_or("").to_string()).zip(pnls(&t)).collect();
    let par = parity(cx);
    let mut v = calc::pnl(&t, &par.as_ref().ok().cloned().unwrap_or_default().into_iter().collect::<Map<_, _>>().into());
    told(&mut v, "pairs_error", par);
    Ok(v)
}
fn montecarlo(cx: &Ctx, _: &Pick) -> Res<Value> { Ok(calc::montecarlo(&pnls(&led::trades(&led::main_db(cx)?)?))) }
fn journal(cx: &Ctx, _: &Pick) -> Res<Value> {
    let c = led::main_db(cx)?;
    let (seats, t) = (led::roster(cx, &c)?, led::trades(&c)?);
    Ok(json!({"trades": t.iter().rev().take(12).map(|x| {
        let m = led::meta(&x["metadata"]);
        json!({"at": at_z(&x["closed_at"]), "label": led::label_of(&seats, x["engine"].as_str().unwrap_or("")), "symbol": x["symbol"], "side": side(&m, "side", "direction"), "reason": first(&m, &["exit_reason", "reason"]), "pnl": round(x["pnl_usd"].as_f64().unwrap_or(0.0), 2)})      // NOT NULL
    }).collect::<Vec<_>>()}))
}
fn day_sum(cx: &Ctx, _: &Pick) -> Res<Value> {
    let (c, since) = (led::main_db(cx)?, cx.ago(DAY));
    let mut notes: Vec<(f64, String, String)> = led::status(cx)?.iter().flat_map(|(e, d)| d["notes"].as_array().into_iter().flatten().filter_map(|n| Some((n[0].as_f64()?, e.clone(), n[1].as_str()?.to_string()))).collect::<Vec<_>>()).collect();
    notes.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(json!({"closed": one(&c, &format!("SELECT COUNT(*) FROM trades WHERE closed_at >= ? AND {REAL}"), [&since])?, "pnl": round(num(&c, &format!("SELECT SUM(pnl_usd) FROM trades WHERE closed_at >= ? AND {REAL}"), [&since])?, 2),
        "opened": one(&c, "SELECT COUNT(*) FROM open_positions WHERE opened_at >= ?", [&since])?, "interest": round(num(&c, "SELECT SUM(pnl_usd) FROM trades WHERE closed_at >= ? AND trade_type = 'floor'", [&since])?, 2),
        "blocked": one(&c, "SELECT COUNT(*) FROM risk_blocks WHERE blocked_at >= ?", [&since])?, "notes": notes.iter().take(5).map(|(t, e, x)| json!({"at": z(*t), "engine": e, "text": x})).collect::<Vec<_>>()}))
}

/// 백테스트와 모의매매 대조(results/parity/<엔진>.json) → 엔진마다 {items, status, checked_at, stale, bad}.
pub(crate) fn parity(cx: &Ctx) -> Res<BTreeMap<String, Value>> {
    let dir = cx.root.join("results/parity");
    let age = |v: &Value| v.as_str().and_then(|s| at_runtime::replay::parse_iso(s.trim_end_matches('Z')).ok()).map_or(f64::INFINITY, |us| cx.now() - us as f64 / 1e6);
    let dead = age(&json_file(&dir.join("state.json"))?.unwrap_or(Value::Null)["last_run"]) > 3600.0;      // 감시 작업이 한 시간 넘게 안 돌았다
    Ok(files(&dir, ".json")?.iter().filter(|p| name(p) != "state.json").filter_map(|p| {
        let r = match json_file(p) { Ok(r) => r?, Err(e) => return Some((name(p).trim_end_matches(".json").to_string(), json!({"items": null, "status": "error", "checked_at": null, "stale": false, "bad": 0, "error": e}))) };      // 빠지면 '대조 대상 아님'으로 보인다
        let limit = if first(&r, &["calendar"]).is_null() || r["calendar"] == false { 2.0 * r["bar_seconds"].as_f64().filter(|b| *b > 0.0).unwrap_or(DAY) } else { 4.0 * DAY };      // 장 달력 엔진은 주말·연휴를 넘긴다
        let bad: i64 = if r["status"] == "ok" { ["exit_differs", "paper_only", "replay_only"].iter().filter_map(|k| r["counts"][*k].as_i64()).sum() } else { 0 };      // 0 인 종류는 적지 않는다
        let e = r["engine"].as_str().unwrap_or(name(p).trim_end_matches(".json")).to_string();
        Some((e, json!({"items": r["items"], "status": r["status"], "checked_at": r["checked_at"], "stale": dead || age(&r["checked_at"]) > limit + 3600.0, "bad": bad})))
    }).collect())
}

/// 대조 결과 한 줄 → 배지 이름.
pub(crate) fn badge(p: Option<&Value>) -> &str {
    let Some(p) = p else { return "none" };
    if p["bad"].as_i64() > Some(0) { "bad" } else if p["stale"] == true { "stale" } else { match p["status"].as_str() { Some("ok") => "ok", Some("data_wait") => "wait", Some("unsupported") => "unsupported", _ => "error" } }
}

// ── LLM 판단 장부 ──
fn llm(cx: &Ctx, _: &Pick) -> Res<Value> {
    Ok(json!({"judges": each(&JUDGES, |(e, _)| judge(cx, e).unwrap_or_else(|x| json!({"engine": e, "error": x})))}))      // 장부 하나를 못 읽으면 그 줄에 까닭
}
fn judge(cx: &Ctx, e: &str) -> Res<Value> {
    let dir = cx.root.join("data").join(e);
    let (js, ev, state) = led::book(cx, e)?;
    let (n, pnl, _) = calc_judge::ninety(&ev, cx.now())?;
    let mut d = json!({"engine": e, "n": n, "pnl": pnl, "failed": js.last().is_some_and(|j| j["status"] == "failed"), "open": null});
    let odd = odd(cx, &dir, &js);
    match &odd { Ok(o) => { let o = o.as_object().unwrap(); d["reasons"] = json!(o.len()); d["odd"] = json!(o.values().filter(|v| count(v) > 0).count()); } Err(e) => d["odd_error"] = json!(e) }
    // 가장 먼저 연 것 하나
    if let Some(p) = state["positions"].as_object().and_then(|p| p.values().min_by(|a, b| a["entry_ms"].as_f64().partial_cmp(&b["entry_ms"].as_f64()).unwrap_or(std::cmp::Ordering::Equal))) {
        let cycle = ev.iter().find(|x| x["type"] == "entry" && x["position"]["trade_id"] == p["trade_id"]).map(|x| &x["cycle"]);
        let why = js.iter().find(|j| Some(&j["cycle"]) == cycle).map_or("", |j| j["decisions"][p["coin"].as_str().unwrap_or("")]["reason"].as_str().unwrap_or(""));
        let up = p["direction"].as_f64().ok_or("a holding of the ledger has no direction")? > 0.0;
        d["open"] = json!({"coin": p["coin"], "side": if up { "long" } else { "short" }, "entry_px": p["entry_px"], "confidence": p["confidence"], "reason": why, "odd": odd.ok().and_then(|o| o.get(why).cloned())});
    }
    Ok(d)
}
/// 이유 → 근거를 못 찾은 숫자. 입력이 수 MB 라 판단 파일이 바뀔 때만 다시 센다.
fn odd(cx: &Ctx, dir: &Path, js: &[Value]) -> Res<Value> {
    let at = mtime(&dir.join("judgments.jsonl")).unwrap_or(0.0);      // 기억의 이름표로만 쓴다
    cx.memo.get(cx, &format!("odd {} {at}", name(dir)), f64::INFINITY, || Ok(reasons::by_reason(&led::lines(&dir.join("snapshots.jsonl"))?, js, &cx.ago(90.0 * DAY)[..10]).into()))
}

// ── 돌아가는 것 ──
pub(crate) fn mtime(p: &Path) -> Option<f64> { Some(p.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs_f64()) }
fn job_logs(cx: &Ctx) -> Res<Vec<PathBuf>> { Ok(files(&cx.root.join("logs"), ".log")?.into_iter().filter(|p| name(p).starts_with("scheduler_")).collect()) }
fn job(k: &str) -> &str {
    match k {
        #[cfg(private)]
        k if k == crate::private::LISTING_JOB.0 => "new listing check",
        "paritywatch" => "parity watch", "judgewatch" => "LLM decision check", "pricealert" => "price alerts", "replaydata" => "quotes for parity", "report_daily" => "daily report", "basiswatch" => "futures price gap watch", "livejudge" => "LLM decisions (coins)", "livejudgesns" => "LLM decisions (Bluesky)", "livejudgepos" => "LLM decisions (position data)",
        "livejudgeus" => "LLM decisions (US stocks)", "bithumbcaution" => "Bithumb caution list", "collect_top_n" => "most traded symbols", "alertflush" => "check for unsent alerts", "dbbackup" => "ledger backup", "morningbrief" => "morning briefing", k => k,
    }
}
/// 봇 사건(이어진 같은 말은 하나로) + 예약 작업이 마지막으로 돈 시각 + Rust 봉 판단.
fn syslog(cx: &Ctx, _: &Pick) -> Res<Value> {
    let c = led::main_db(cx)?;
    let mut out: Vec<Value> = vec![];
    for e in if has(&c, "events")? { rows(&c, "SELECT timestamp, event_type, severity, message FROM events ORDER BY id DESC LIMIT 40", [])? } else { vec![] } {
        let text = if e["event_type"] == "bot_start" { json!("bot started") } else { e["message"].clone() };
        match out.last_mut() { Some(l) if l["text"] == text => l["n"] = json!(l["n"].as_i64().unwrap_or(0) + 1), _ => out.push(json!({"at": at_z(&e["timestamp"]), "who": "bot", "level": e["severity"], "text": text, "n": 1})) }
    }
    let row = |t: f64, who: &str, text: String| json!({"at": z(t), "who": who, "level": "info", "text": text, "n": 1});
    let logs = job_logs(cx).unwrap_or_else(|e| { out.push(row(cx.now(), "schedule", format!("could not read the folder of job logs ({e})"))); vec![] });
    out.extend(logs.iter().filter_map(|p| Some(row(mtime(p)?, "schedule", job(name(p).trim_start_matches("scheduler_").trim_end_matches(".log")).into()))));
    out.extend(led::status(cx)?.iter().filter_map(|(e, d)| Some(row(d["judged_at"].as_f64()?, "Rust", match d["judged_s"].as_f64() { Some(s) => format!("{e} bar decision, {s} s after the close"), None => format!("decision of {e}") }))));
    out.sort_by(|a, b| b["at"].as_str().cmp(&a["at"].as_str()));
    out.truncate(12);
    Ok(json!({"rows": out}))
}
fn programs(cx: &Ctx, _: &Pick) -> Res<Value> {
    let md = match cx.md("/health", 5, &[]).and_then(|h| Ok((h["ok"] == true, h["series"].as_u64().ok_or("market data service: unknown answer")?))) { Ok((ok, n)) => (ok && n > 0, format!("{n} bar series")), Err(e) => (false, e) };
    let trade = match led::status(cx) { Ok(st) => { let live = st.values().filter(|d| led::live(d)).count(); (live > 0 && live == st.len(), format!("Rust, strategies {live}/{}", st.len())) } Err(e) => (false, e) };
    let mut out = vec![json!({"name": "Market data", "ok": md.0, "detail": md.1}), json!({"name": "Decisions · orders", "ok": trade.0, "detail": trade.1})];
    // 둘째 프로그램은 대신 감시할 때만 상태를 적는다 — 쉬는 동안 살아 있는지는 여기서 알 수 없다
    let cover: Vec<String> = crate::read_ops::seats(cx).unwrap_or_default().into_iter().filter(|(_, d)| d["stale"] == false && d["state"] == "covering").map(|x| x.0).collect();      // 못 읽은 까닭은 바로 위 줄에 있다
    out.push(json!({"name": "Covering", "ok": if cover.is_empty() { None } else { Some(true) }, "detail": if cover.is_empty() { "Only closes positions when trading stops. Writes no status while it rests".into() } else { format!("closing for {} strategies now: {}", cover.len(), cover.join(", ")) }}));
    let (age, issues) = crate::read_ops::desk(cx);
    out.push(json!({"name": "Alerts · account watch", "ok": age.map(|a| a <= crate::read_ops::DESK_S && issues.is_empty()), "detail": if issues.is_empty() { "drawdown, margin, interest, alerts".into() } else { issues.join(", ") }}));
    for (n, f, what) in [("Scheduled jobs", job_logs(cx), "parity, data collection"), ("Order book · liquidation collection", Ok(vec![cx.root.join("data/orderbook/collector_status.json")]), "research data")] {
        let last = f.map(|f| f.iter().filter_map(|p| mtime(p)).max_by(f64::total_cmp));
        out.push(match last { Err(e) => json!({"name": n, "ok": null, "detail": e}), Ok(None) => json!({"name": n, "ok": null, "detail": format!("{what}. No record of a run")}), Ok(Some(t)) => json!({"name": n, "ok": cx.now() - t < 900.0, "detail": what}) });
    }
    out.push(json!({"name": "Messenger", "ok": null, "detail": "Discord alerts. There is no file that tells its state"}));
    Ok(json!({"programs": out}))
}
/// 아침 브리핑 파일 그대로 — 화면을 열 때 다시 계산하지 않는다.
fn brief(cx: &Ctx, _: &Pick) -> Res<Value> {
    let p = cx.root.join("reports/morning_briefing/latest.json");
    let d = match json_file(&p)? { None => json!({}), Some(d) if d["snapshot"]["date"].is_string() => d, _ => return Err("the briefing file has no date".into()) };
    let or = |v: &Value| if v.is_array() { v.clone() } else { json!([]) };
    Ok(json!({"at": d["snapshot"]["date"], "totals": d["snapshot"]["totals"], "summary": first(&d, &["summary"]), "error": d["error"], "odd": or(&d["odd"]), "look": d["sorted"]["look"], "watch": d["sorted"]["watch"], "skip": d["sorted"]["skip"]}))
}

// ── 점검 ──
fn usd(v: f64) -> String { format!("{}${}", if v > 0.0 { "+" } else if v < 0.0 { "−" } else { "" }, comma(v, 2)) }

/// Pre-live checklist of the engine the table names (registry LIVE_CHECK). Verdicts only — passing turns nothing on.
fn checklist(cx: &Ctx, _: &Pick) -> Res<Value> {
    const ENGINE: &str = at_engines::registry::LIVE_CHECK;
    // what could not be read is not 'no' but 'unknown' + the reason
    let bt = led::settlement(cx).and_then(|r| r["engines"].as_array().into_iter().flatten().find(|e| e["engine"] == ENGINE).map(|e| Ok((e["pnl_usd"].as_f64().ok_or("the settlement has no P&L")?, e["trades"].clone()))).transpose());
    let bt = match bt { Err(e) => (None, e), Ok(None) => (Some(false), "no settlement".into()), Ok(Some((p, n))) => (Some(p > 0.0), format!("{n} trades · {}", usd(p))) };
    let par = parity(cx).map(|mut l| l.remove(ENGINE).unwrap_or(json!({}))).unwrap_or_else(|e| json!({"error": e}));
    let done: Vec<f64> = pnls(&led::trades(&led::main_db(cx)?)?.into_iter().filter(|t| t["engine"] == ENGINE).collect::<Vec<_>>());
    let won: f64 = done.iter().sum();
    let item = |text: &str, ok: Option<bool>, detail: Value| json!({"text": text, "ok": ok, "detail": detail});
    let engine = at_engines::registry::of_engine(ENGINE).map_or(ENGINE, |s| s.decl.label);      // the screen shows which engine the panel checks
    Ok(json!({"engine": engine, "items": [
        item("Backtest with costs makes money", bt.0, bt.1.into()),
        if par["error"].is_null() { item("Backtest and paper trades match", Some(par["status"] == "ok" && par["stale"] == false && par["bad"] == 0), par["checked_at"].clone()) } else { item("Backtest and paper trades match", None, par["error"].clone()) },
        item("Paper trading in profit after one round trip", Some(won > 0.0), if done.is_empty() { "0 trades".into() } else { format!("{} trades · {}", done.len(), usd(won)) }.into()),
        item("Real orders connected", Some(false), "not built".into()), item("Decision to switch", None, "the user's".into())]}))
}

type Told = Res<(Option<bool>, String)>;
/// 안전장치 — 지금 파일과 원장을 읽어 그때그때 판정한다. 참 = 지켜짐 · 거짓 = 어긋남 · null = 모름(자료가 없거나 낡음).
fn safety(cx: &Ctx, p: &Pick) -> Res<Value> {
    let (specs, mut lost) = led::specs(cx);
    let man = match json_file(&manual_file(cx, "manual.spec.json")) { Ok(None) => json!({}), Ok(Some(m)) if !m["wallet_key"].as_str().unwrap_or("").is_empty() => m, _ => { lost.push("manual paper orders".into()); json!({}) } };      // none = manual orders are not used
    // lines judged from the specs: with an unreadable spec none of them says 'kept' (that one may be the real wallet)
    let on_specs = |r: Told| r.map(|(ok, d)| if ok == Some(false) || lost.is_empty() { (ok, d) } else { (None, format!("unreadable specs: {}", lost.join(", "))) });
    let l = [("Real orders are off", on_specs(s_paper(&specs, &man))), ("Leverage limit", on_specs(s_leverage(cx, &specs, &man))), ("Order limits", on_specs(s_limits(cx, p, &specs))), ("Stops are watched", on_specs(s_watch(cx, &specs))),
        ("Backtest and paper trades match", on_specs(s_parity(cx, &specs))), ("Wallets match the ledger", s_wallet(cx)), ("Ledger backup (once a day)", s_backup(cx))];
    Ok(json!({"items": l.into_iter().map(|(text, r)| { let (ok, d) = r.unwrap_or_else(|e| (None, format!("could not check ({e})"))); json!({"text": text, "ok": ok, "detail": d}) }).collect::<Vec<_>>()}))      // a check that could not run is not a pass
}
type Specs = BTreeMap<String, Value>;
fn s_paper(specs: &Specs, man: &Value) -> Told {
    let keys = |s: &Value| [&s["wallet_key"], &s["account"]].into_iter().chain(s["wallets"].as_object().into_iter().flat_map(|w| w.values().map(|x| &x["key"]))).filter_map(|k| k.as_str().filter(|k| !k.is_empty()).map(String::from)).collect::<Vec<_>>();
    let none: Vec<&str> = specs.iter().filter(|(_, s)| keys(s).is_empty()).map(|x| x.0.as_str()).collect();
    let all: Vec<String> = specs.values().chain([man]).flat_map(keys).collect();
    let real: Vec<&str> = all.iter().map(String::as_str).filter(|k| !k.split(':').next().unwrap_or("").contains("paper")).collect();
    Ok(if !real.is_empty() { (Some(false), format!("connected to a real wallet: {}", real.join(", "))) } else if specs.is_empty() { (None, "no engine specs".into()) } else if !none.is_empty() { (None, format!("strategies without a wallet written in: {}", none.join(", "))) } else { (Some(true), format!("all {} wallets are paper", all.len())) })
}
fn s_leverage(cx: &Ctx, specs: &Specs, man: &Value) -> Told {
    let cap = |n: &str| if specs.get(n).is_some_and(|s| s["strategy"].as_str().and_then(at_engines::registry::find).is_some_and(|x| x.decl.hedge()) || s["strategy"] == "stable_kimp") { HEDGE_SHORT_MAX_LEVERAGE as f64 } else { 1.0 };
    let over: Vec<&str> = specs.iter().filter(|(n, s)| s["leverage"].as_f64().unwrap_or(1.0) > cap(n)).map(|x| x.0.as_str()).collect();      // 1배 전략은 배율을 적지 않는다(설정이 1 이 아니면 명세를 만들지 않는다)
    if !over.is_empty() { return Ok((Some(false), format!("over the limit: {}", over.join(", ")))) }
    let mut seen = led::status(cx)?;
    if man.as_object().is_some_and(|m| !m.is_empty()) { seen.insert("manual paper orders".into(), led::aged(cx, json_file(&manual_file(cx, "manual.status.json")).ok().flatten().unwrap_or(json!({})))); }      // unreadable = stale → stays in 'not measured' below
    let now: BTreeMap<&str, f64> = seen.iter().filter(|(_, d)| d["stale"] == false).filter_map(|(n, d)| Some((n.as_str(), d["margin"]["effective_leverage"].as_f64()?))).collect();
    let hot: Vec<String> = now.iter().filter(|(n, v)| **v > cap(n) * 1.1).map(|(n, v)| format!("{n} {v:.2}x")).collect();      // with the same config it rises when losses shrink the margin
    if !hot.is_empty() { return Ok((None, format!("the config is within the limit, but the actual leverage is high: {}", hot.join(", ")))) }
    let dark: Vec<&str> = specs.iter().map(|(n, s)| (n.as_str(), s)).chain([("manual paper orders", man)]).filter(|(n, s)| !first(s, &["perp"]).is_null() && !now.contains_key(n)).map(|x| x.0).collect();      // a futures engine without a measured value now
    let most = now.values().copied().max_by(f64::total_cmp);
    let tail = if !dark.is_empty() { format!("strategies whose actual leverage could not be measured: {}", dark.join(", ")) } else { most.map_or("actual leverage has no measured value now".into(), |v| format!("highest actual leverage now {v:.2}x")) };
    Ok(((!specs.is_empty() && most.is_some() && dark.is_empty()).then_some(true), format!("1x, {HEDGE_SHORTS} up to {HEDGE_SHORT_MAX_LEVERAGE}x · {tail}")))
}
#[cfg(private)]
use crate::private::HEDGE_SHORTS;
#[cfg(not(private))]
const HEDGE_SHORTS: &str = "hedge shorts only";
fn s_limits(cx: &Ctx, p: &Pick, specs: &Specs) -> Told {
    let coin: Vec<_> = specs.iter().filter(|(_, s)| s["account"].is_null()).collect();      // 미국 주식 ETF 엔진은 종목당 한도가 없다(목표 비중대로 산다)
    let miss: Vec<&str> = coin.iter().filter(|(_, s)| ["max_notional_per_coin_usd", "max_positions_per_strategy", "max_orders_per_minute"].iter().any(|k| s["limits"][*k].as_f64().unwrap_or(0.0) <= 0.0)).map(|x| x.0.as_str()).collect();
    let r = risk(cx, p)?;
    let v = |k: &str| r[k].as_f64().unwrap_or(0.0);
    let ok = miss.is_empty() && v("coin_max") <= v("coin_limit") && v("engine_max") <= v("engine_limit");
    Ok(((!coin.is_empty()).then_some(ok), if !miss.is_empty() { format!("strategies without limits: {}", miss.join(", ")) } else { format!("per coin ${} / ${} · per strategy {} / {} positions · {} orders a minute", comma(v("coin_max"), 0), comma(v("coin_limit"), 0), r["engine_max"], r["engine_limit"], r["orders_limit"]) }))
}
fn s_watch(cx: &Ctx, specs: &Specs) -> Told {
    let (mut st, seats) = (led::status(cx)?, seats(cx)?);
    for n in specs.keys() { st.entry(n.clone()).or_insert(json!({"stale": true, "age_s": 0})); }      // 상태 파일이 아예 없는 엔진도 '멈춤'으로 센다
    let mut bad: Vec<String> = st.iter().filter_map(|(e, d)| {
        let why = if !d["fault"].is_null() || d["stale"] == true { bad_state(d)? } else if !first(d, &["px_bad"]).is_null() { json!("price cut off") } else { bad_state(d)? };
        Some(format!("{}: {}", led::label_of(&seats, e), why.as_str().unwrap_or("state unknown")))
    }).collect();
    if let Some(w) = manual_watch(cx).0 { bad.push(format!("manual paper orders: {w}")) }
    if !bad.is_empty() { return Ok((Some(false), bad.join(" · "))) }
    let old = st.values().filter_map(|d| d["age_s"].as_f64()).fold(0.0, f64::max);
    Ok(((!st.is_empty()).then_some(true), format!("{} strategies watching · oldest status {old:.0} s ago", st.len())))
}
fn s_parity(cx: &Ctx, specs: &Specs) -> Told {
    let (b, seats) = (parity(cx)?, seats(cx)?);
    let of = |f: &dyn Fn(Option<&Value>) -> bool| specs.keys().filter(|e| f(b.get(*e))).map(|e| led::label_of(&seats, e)).collect::<Vec<_>>().join(", ");
    let bad = of(&|x| x.is_some_and(|x| x["bad"] != 0));
    let old = of(&|x| x.is_none_or(|x| x["stale"] == true || x["status"] != "ok"));      // 견준 거래가 없다 — '다름'이 아니라 '못 잰 것'
    Ok(if !bad.is_empty() { (Some(false), format!("differs: {bad}")) } else if !old.is_empty() || specs.is_empty() { (None, format!("not measured yet: {old}")) } else { (Some(true), format!("all {} strategies are the same", specs.len())) })
}
fn s_wallet(cx: &Ctx) -> Told {
    let Some(w) = json_file(&cx.root.join("data/wallet_status.json"))? else { return Ok((None, "no wallet status file".into())) };
    let (ws, age) = (w["wallets"].as_array().cloned().unwrap_or_default(), cx.now() - w["at"].as_f64().ok_or("no time of the wallet check")?);
    if ws.is_empty() { return Ok(if w["wallets"].is_array() && !led::traded(cx)? { (Some(true).filter(|_| age <= 7200.0), crate::calc::ops::NO_TRADE.into()) } else { (None, "the wallet status file has no wallet".into()) }) }
    let mut short = vec![];
    for x in &ws {
        let (Some(have), Some(need), Some(top)) = (x["have_usd"].as_f64(), x["need_usd"].as_f64(), x["topup_usd"].as_f64()) else { return Err("unknown shape".into()) };
        if have < need - 0.01 || top != 0.0 { short.push(x["key"].as_str().unwrap_or("?").rsplit(':').next().unwrap_or("?")) }
    }
    let ok = (age <= 7200.0).then_some(short.is_empty());
    Ok((ok, if short.is_empty() { format!("{} wallets, none short of the ledger · checked {:.0} min ago", ws.len(), age / 60.0) } else { format!("short: {}", short.join(", ")) }))
}
fn s_backup(cx: &Ctx) -> Told {
    let f: Vec<PathBuf> = files(&cx.root.join("reports/db_backup"), ".tar.gz")?.into_iter().filter(|p| name(p).len() == 17).collect();      // 2026-12-26.tar.gz
    let Some(last) = f.last() else { return Ok((Some(false), "no backup".into())) };
    if last.metadata().is_ok_and(|m| m.len() == 0) { return Ok((Some(false), format!("the last backup {} is an empty file", name(last)))) }
    let at = mtime(last).ok_or("could not read the time of the backup file")?;
    Ok((Some(cx.now() - at < 26.0 * 3600.0), format!("last {} · {} kept", &name(last)[..10], f.len())))
}
