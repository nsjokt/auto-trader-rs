//! Addresses that read ledgers, judgement ledgers and settlement files: used by the engine screen, the chart screen and the messenger. All read only.
use crate::calc::{context, engine as calc, judge, round, settled};
use crate::ctx::{config, files, json_file, name, told, Ctx};
use crate::ledger::{self as led, arr, has, label, meta, rows, Seat, judges, SINCE};
use crate::read_board::{badge, parity};
use crate::route::{get, Route, Weight::{Heavy, Light}};
use crate::strategy::{self, PLANS};
use at_data::{collect::registered_stocks, httpd::{Body, Req, Resp}};
use at_runtime::data::{read_candles, Candle, Res};
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const ROUTES: &[Route] = &[
    get("/api/v2/engines", Light, |cx, q, _| match since(cx, q) { Some(s) => ok(cx.memo.get(cx, &format!("engines {}", q.arg("period").unwrap_or("")), 5.0, || engines(cx, q.arg("period").unwrap_or("since_isolation"), &s))), None => Resp::error(400, "bad_period") }),
    get("/api/v2/engines/{engine}", Light, engine),
    get("/api/v2/names", Light, |_, _, _| Resp::json(200, &names())),
    get("/api/v2/engines/{engine}/backtest", Light, |cx, _, a| ok(led::settlement(cx).and_then(|s| trades_of(cx, &s)).and_then(|r| Ok(json!({"engine": a[0], "detail": r.map(|r| settled::detail(&r, a[0])).transpose()?}))))),
    get("/api/v2/judge/{book}", Heavy, seen),
    get("/api/backtest_replay", Heavy, |cx, q, _| match (q.arg("strategy"), q.arg("coin")) { (Some(s), Some(c)) => Resp::json(200, &replay(cx, s, &c.to_uppercase(), q.arg("with_candles") == Some("true")).unwrap_or_else(|e| json!({"error": e}))), _ => Resp::error(400, "strategy and coin are needed") }),
    get("/api/v2/trade_context", Light, context),
    get("/api/v2/verdicts", Light, |cx, _, _| ok(verdicts(cx))),
    get("/api/v2/verdicts/{file}/trades", Light, |cx, _, a| if !plain(a[0], b"_.+-", 200) { Resp::error(400, "bad name") } else { file(cx.root.join(format!("reports/judge/trades/{}.json", a[0])), || Resp::error(404, "no trades were kept with this verdict")) }),
    get("/api/v2/pine", Light, |cx, _, _| ok(pine(cx))),
    get("/api/v2/pine/{script}/{tag}", Light, |cx, _, a| if !a.iter().all(|s| plain(s, b"_.-", 120)) { Resp::error(400, "bad name") } else { file(cx.root.join(format!("reports/pine/{}/{}.json", a[0], a[1])), || Resp::error(404, "no result")) }),
    get("/api/equity/snapshots", Light, |cx, q, _| match int(q, "limit") { Ok(n) => ok(snapshots(cx, q.arg("engine").unwrap_or("TOTAL"), n.unwrap_or(400))), Err(r) => r }),
    get("/api/price_alerts", Light, |cx, q, _| ok(alerts(cx).map(|l| { let hit = |a: &Value, k: &str, v: Option<String>| v.is_none_or(|v| v.is_empty() || a[k] == v); json!({"alerts": l.into_iter().filter(|a| hit(a, "coin", q.arg("coin").map(str::to_uppercase)) && hit(a, "exchange", q.arg("exchange").map(str::to_lowercase))).collect::<Vec<_>>()}) }))),
    get("/api/tv/drawings", Light, |cx, q, _| match drawing(cx, q.arg("ns").unwrap_or("tvchart"), q.arg("key").unwrap_or("x")) { Some(p) => file(p, || Resp::json(200, &json!({}))), None => Resp::error(400, "bad ns/key") }),
    get("/api/tv/symbols", Light, |cx, _, _| ok(config(cx).map(|c| {
        let (mut out, mut l) = (json!({}), vec!["BTC".to_string(), "ETH".into()]);
        for p in PLANS.iter() { l.extend(told(&mut out, "symbols_error", p.coins(&c)).into_iter().flatten()) }
        l.sort();
        l.dedup();
        out["symbols"] = json!(l);
        out
    }))),
    get("/api/tv/positions", Light, |cx, _, _| ok(held(cx))),
    get("/api/live/strategies", Light, |cx, _, _| strategies(cx).unwrap_or_else(|e| Resp::error(503, &e))),
    get("/api/bot/trades", Light, |cx, q, _| match (q.arg("strategy"), q.arg("coin")) { (Some(s), Some(c)) => match int(q, "limit") { Ok(n) => ok(trades(cx, s, &c.to_uppercase(), n.unwrap_or(100) as usize).map(|t| json!({"trades": t}))), Err(r) => r }, _ => Resp::error(400, "strategy and coin are needed") }),
    get("/api/bot/live_state/{strategy}/{coin}", Light, |cx, _, a| ok(live_state(cx, a[0], &a[1].to_uppercase()))),
];

pub fn ok(r: Res<Value>) -> Resp { match r { Ok(v) => Resp::json(200, &v), Err(e) => Resp::error(503, &e) } }
/// Number argument. Not given = None, given but not a number = 400 — a default would answer something nobody asked.
pub fn int(q: &Req, k: &str) -> Result<Option<u32>, Resp> { q.arg(k).map(|n| n.parse().map_err(|_| Resp::error(400, &format!("{k} is an integer of 0 or more")))).transpose() }
/// Saved JSON as it is. There but broken = 500 — told 'none', the screen would write over it at its next save.
fn file(p: PathBuf, none: impl Fn() -> Resp) -> Resp { match json_file(&p) { Ok(Some(v)) => Resp::json(200, &v), Ok(None) => none(), Err(_) => Resp::error(500, "could not read what was saved") } }      // json_file leaves the reason in the log
/// Only characters that may be in a file name.
pub fn plain(s: &str, more: &[u8], max: usize) -> bool { !s.is_empty() && s.len() <= max && s != "." && !s.contains("..") && s.bytes().all(|b| b.is_ascii_alphanumeric() || more.contains(&b)) }
/// The file a drawing is saved in. None for an odd name.
pub fn drawing(cx: &Ctx, ns: &str, key: &str) -> Option<PathBuf> { [ns, key].iter().all(|s| plain(s, b"_:.-", 80)).then(|| cx.root.join(format!("data/tv_drawings/{ns}__{key}.json"))) }

// ── list and detail of engines ──
/// Start of the chosen period. "" = all.
fn since(cx: &Ctx, q: &Req) -> Option<String> {
    Some(match q.arg("period").unwrap_or("since_isolation") { "7d" => cx.ago(7.0 * 86_400.0), "30d" => cx.ago(30.0 * 86_400.0), "90d" => cx.ago(90.0 * 86_400.0), "since_isolation" => SINCE.into(), "all" => String::new(), _ => return None })
}
/// One line of the list. group = the strategy. Coins and judgement ledgers have no seat.
pub struct Line<'a> { pub engine: String, pub label: String, pub group: String, pub group_label: String, pub status: &'static str, pub coin: bool, pub seat: Option<&'a Seat> }
/// All engines: coins (in the order of the strategy table) → stocks → judgement ledgers.
pub fn lines<'a>(cx: &Ctx, c: &Connection, seats: &'a [Seat]) -> Res<Vec<Line<'a>>> {
    let mut out: Vec<Line> = vec![];
    // reconcile = a row left by an engine that was renamed or deleted
    for r in if has(c, "engine_control")? { rows(c, "SELECT engine_name, active, COALESCE(paused_reason, '') AS why FROM engine_control WHERE active = 1 OR COALESCE(paused_reason, '') NOT LIKE 'reconcile:%' ORDER BY rowid", [])? } else { vec![] } {
        let engine = r["engine_name"].as_str().unwrap_or("").to_string();
        let (group, name) = match (strategy::of(&engine), seats.iter().find(|s| s.engine == engine && !s.aux)) { (Some(p), _) => (p.id.to_string(), p.label.to_string()), (None, Some(s)) => (s.strategy.clone(), s.strategy.clone()), _ => continue };      // a new strategy not in the table yet shows too when it runs
        let status = if r["why"] != "" { "paused" } else if r["active"] == 1 { "active" } else { "off" };
        out.push(Line { label: label(&engine, &name), engine, group, group_label: name, status, coin: true, seat: None });
    }
    out.sort_by_key(|l| PLANS.iter().position(|p| p.id == l.group).unwrap_or(PLANS.len()));
    out.extend(seats.iter().filter(|s| s.aux).map(|s| Line { engine: s.engine.clone(), label: s.label.clone(), group: s.strategy.clone(), group_label: s.label.clone(), status: if s.state.is_none() { "off" } else if s.ok { "active" } else { "paused" }, coin: false, seat: Some(s) }));
    out.extend(judges(cx).iter().map(|(e, n)| Line { engine: e.to_string(), label: n.to_string(), group: e.to_string(), group_label: n.to_string(), status: if !led::judge_on(cx, e) { "off" } else if cx.root.join("data").join(e).join("judgments.jsonl").metadata().is_ok_and(|m| m.len() > 0) { "active" } else if led::judge_ran(cx, e) { "paused" } else { "off" }, coin: false, seat: None }));
    Ok(out)
}
/// Allocated capital. Empty while there is no wallet file yet.
fn alloc(cx: &Ctx) -> Res<HashMap<String, f64>> {
    match json_file(&cx.root.join("data/wallet_status.json"))? { None => Ok(HashMap::new()), Some(w) if w["wallets"].is_array() => Ok(calc::allocations(&w)), _ => Err("the wallet status file has no list of wallets".into()) }
}

/// The one place list and detail share → their numbers cannot differ. {stats, positions, trades}
fn view(cx: &Ctx, c: &Connection, l: &Line, from: &str, alloc: &HashMap<String, f64>) -> Res<Value> {
    if let Some(s) = l.seat { return Ok(calc::equity(&led::stock_state(s.state.as_ref())?, &l.engine, &from[..from.len().min(10)])) }
    if !l.coin {
        let (n, pnl, win) = judge::ninety(&led::book(cx, &l.engine)?.1, cx.now())?;
        let mut s = calc::stats(&[], &[], None);
        s["n"] = json!(n); s["pnl_usd"] = json!(pnl); s["winrate"] = json!(win);
        return Ok(json!({"stats": s, "positions": [], "trades": []}));
    }
    let t: Vec<Value> = rows(c, "SELECT engine, symbol, opened_at, closed_at, size_usd, pnl_usd, metadata FROM trades WHERE engine = ? AND closed_at >= ? ORDER BY closed_at DESC", [&l.engine[..], from])?.iter().map(calc::trade).collect();
    let mut p: Vec<Value> = rows(c, "SELECT engine, position_id, symbol, size_usd, opened_at, engine_state FROM open_positions WHERE engine = ? ORDER BY opened_at DESC", [&l.engine])?.iter().map(calc::position).collect();
    led::exits(cx, &mut p);
    let nums = |k: &str| t.iter().filter_map(|x| x[k].as_f64()).collect::<Vec<_>>();
    Ok(json!({"stats": calc::stats(&nums("pnl_usd"), &nums("pnl_pct"), alloc.get(&l.engine).copied()), "positions": p, "trades": t}))
}

fn engines(cx: &Ctx, period: &str, from: &str) -> Res<Value> {
    let c = led::main_db(cx)?;
    let mut top = json!({});
    let (seats, par, alloc) = (led::roster(cx, &c)?, told(&mut top, "parity_error", parity(cx)), told(&mut top, "alloc_error", alloc(cx)).unwrap_or_default());
    let all = lines(cx, &c, &seats)?;
    let (mut out, mut stock, mut coin_pnl, mut eq) = (vec![], vec![], Some(0.0), (Some(0.0), 0.0));
    for l in &all {
        // an unreadable file empties only its own row — the other engines stay
        let v = view(cx, &c, l, from, &alloc).unwrap_or_else(|e| { eprintln!("engine list {}: {e}", l.engine); let mut s = calc::stats(&[], &[], None); s["pnl_usd"] = Value::Null; json!({"stats": s, "positions": [], "trades": [], "error": e}) });
        let (s, held) = (&v["stats"], v["positions"].as_array().cloned().unwrap_or_default());
        // With one engine unknown the total is unknown too
        let add = |x: Option<f64>| Some(x? + s["pnl_usd"].as_f64()?);
        if l.coin { coin_pnl = add(coin_pnl) } else if l.seat.is_some() { eq = (add(eq.0), eq.1 + s["alloc_usd"].as_f64().unwrap_or(0.0)); }
        let mut row = json!({"engine": l.engine, "label": l.label, "group": l.group, "group_label": l.group_label, "about": about(&l.group), "terms": at_engines::registry::find(&l.group).map_or(&[][..], |s| s.terms), "status": if v["error"].is_null() { l.status } else { "off" }, "parity_badge": par.as_ref().map_or("error", |p| badge(p.get(&l.engine))), "controllable": l.coin, "open": held.len(), "stats": s});
        if !v["error"].is_null() { row["error"] = v["error"].clone() }
        out.push(row);
        if l.seat.is_some() { stock.extend(held) }
    }
    // The account's profit needs the trades of engines not on the list as well (virtual interest, retired engines)
    let listed: HashSet<&str> = all.iter().map(|l| &l.engine[..]).collect();
    let rest = rows(&c, "SELECT engine, COUNT(*) AS n, SUM(pnl_usd) AS pnl FROM trades WHERE closed_at >= ? GROUP BY engine ORDER BY engine", [from])?;
    let (floor, old): (Vec<_>, Vec<_>) = rest.into_iter().filter(|r| !listed.contains(r["engine"].as_str().unwrap_or(""))).partition(|r| r["engine"] == "floor_income");
    let sum = |v: &[Map<String, Value>]| (v.iter().filter_map(|r| r["n"].as_i64()).sum::<i64>(), round(v.iter().filter_map(|r| r["pnl"].as_f64()).sum::<f64>(), 2));      // so that the rows on the screen add up to the account's profit
    let extras: Vec<Value> = [("floor_income", "Virtual interest (idle cash)", &floor, false), ("retired", "Retired engines", &old, true)].iter().filter(|x| !x.2.is_empty()).map(|(k, n, v, each)| {
        let e: Vec<Value> = v.iter().filter(|_| *each).map(|r| json!({"engine": r["engine"], "n": r["n"], "pnl_usd": round(r["pnl"].as_f64().unwrap_or(0.0), 2)})).collect();
        json!({"key": k, "label": n, "n": sum(v).0, "pnl_usd": sum(v).1, "engines": e})
    }).collect();
    // The coin account and the stock wallets have separate capital — in one number, a loss on stocks would be divided by the coin capital
    let (acct, cap) = (coin_pnl.map(|p| round(p + sum(&floor).1 + sum(&old).1, 2)), told(&mut top, "capital_error", led::capital(cx, &c)).map(|v| round(v, 2)));
    let legs = seats.iter().map(|s| (s.engine.clone(), s.legs.clone())).collect();
    let v = json!({"period": period, "capital_usd": cap, "engines": out, "summary": {"account": {"pnl_usd": acct, "pnl_pct": acct.zip(cap).map(|(p, c)| round(p / c * 100.0, 2))},
        "equity": seats.iter().any(|s| s.aux).then(|| json!({"pnl_usd": eq.0.map(|p| round(p, 2)), "alloc_usd": eq.1, "pnl_pct": eq.0.filter(|_| eq.1 != 0.0).map(|p| round(p / eq.1 * 100.0, 2))})),
        "extras": extras, "pre_isolation": from < SINCE, "exposure": calc::exposure(&rows(&c, "SELECT engine, symbol, trade_type, size_usd, engine_state FROM open_positions", [])?, &legs, &stock)}});
    top.as_object_mut().unwrap().extend(v.as_object().unwrap().clone());
    Ok(top)
}

fn engine(cx: &Ctx, q: &Req, a: &[&str]) -> Resp {
    let Some(from) = since(cx, q) else { return Resp::error(400, "bad_period") };
    match detail(cx, a[0], &from) { Ok(Some(v)) => Resp::json(200, &v), Ok(None) => Resp::error(404, "engine_not_found"), Err(e) => Resp::error(503, &e) }
}
fn detail(cx: &Ctx, e: &str, from: &str) -> Res<Option<Value>> {
    let c = led::main_db(cx)?;
    let seats = led::roster(cx, &c)?;
    let Some(l) = lines(cx, &c, &seats)?.into_iter().find(|l| l.engine == e) else { return Ok(None) };
    let alloc = alloc(cx);
    let mut v = view(cx, &c, &l, from, alloc.as_ref().unwrap_or(&HashMap::new()))?;
    told(&mut v, "alloc_error", alloc);
    let hedge = l.coin && strategy::of(e).is_some_and(|p| p.hedge());
    let held: Vec<Value> = v["positions"].as_array().cloned().unwrap_or_default();
    let px = if hedge { HashMap::new() } else { led::prices(cx, &c, &held.iter().map(|p| p["position_id"].clone()).collect::<Vec<_>>())? };
    for p in v["positions"].as_array_mut().into_iter().flatten() {
        let x = if l.seat.is_some() { led::last_close(cx, p["symbol"].as_str().unwrap_or("")) } else { px.get(p["position_id"].as_str().unwrap_or("")).cloned().unwrap_or(Err(if hedge { "a strategy that trades the price gap of two markets — its P&L is not measured on one price" } else { "no record of the opening order, so it is unknown which symbol's price to look at" }.into())) };
        calc::mark(p, x);
    }
    let mut syms: Vec<Value> = vec![];
    for x in ["positions", "trades"].iter().flat_map(|k| v[*k].as_array().into_iter().flatten()) { if !syms.contains(&x["symbol"]) { syms.push(x["symbol"].clone()) } }
    let judge = if l.coin || l.seat.is_some() { Value::Null } else {
        cx.memo.get(cx, &format!("judge {e}"), 30.0, || { let (js, ev, st) = led::book(cx, e)?; judge::detail(&js, &ev, &st, &led::lines(&cx.root.join("data").join(e).join("snapshots.jsonl"))?, cx.now(), e == "live_judge_us") })?
    };
    let (venue, tf) = if l.seat.is_some() { ("equity", "1d") } else { (strategy::venue(e), strategy::tf(e)) };
    if let Some(p) = told(&mut v, "gap_error", parity(cx)).and_then(|mut p| p.remove(e)) {      // written by the comparison of paper with the replay (at-jobs parity)
        if let Some(x) = p["error"].as_str().or(p["why"].as_str()) { v["gap_error"] = json!(x) }
        if p["gap"].is_object() { v["gap"] = p["gap"].clone(); v["gap"]["at"] = p["checked_at"].clone(); v["gap"]["stale"] = p["stale"].clone() }
    }
    let bt = told(&mut v, "backtest_error", led::settlement(cx)).map_or(Value::Null, |s| settled::row(&s, e));
    for (k, x) in [("engine", json!(e)), ("label", json!(l.label)), ("hedge", json!(hedge || crate::ledger::retired(e))),("exchange", json!(venue)), ("tf", json!(tf)), ("symbols", json!(syms)), ("backtest", bt), ("judge", judge), ("as_of", json!(cx.ago(0.0) + "Z"))] { v[k] = x }
    Ok(Some(v))
}

/// The data one judgement saw at that time. The snapshot file grows with every cycle, so only the cycle and symbol asked for are sent.
fn seen(cx: &Ctx, q: &Req, a: &[&str]) -> Resp {
    let Some((e, _)) = judges(cx).into_iter().find(|j| j.0 == a[0]) else { return Resp::error(404, "no such decision ledger") };
    let (Some(cycle), Some(coin)) = (q.arg("cycle"), q.arg("coin")) else { return Resp::error(400, "cycle and coin are needed") };
    let find = |f: &str| led::lines(&cx.root.join("data").join(&e).join(f)).map(|l| l.into_iter().rfind(|r| r["cycle"] == cycle));
    let (snap, judged) = match (find("snapshots.jsonl"), find("judgments.jsonl")) { (Ok(s), Ok(j)) => (s, j), (Err(e), _) | (_, Err(e)) => return Resp::error(503, &e) };
    let Some(snap) = snap else {
        return Resp::error(404, match judged.as_ref().map(|j| j["status"] == "missed") { Some(true) => "too late, the model was not called in this round — there is no data it saw", Some(false) => "there is a decision, but the data it saw was not saved", None => "no record of that round" });
    };
    judge::seen(&snap["snapshot"], &judged.unwrap_or_default(), coin, e == "live_judge_us").map_or_else(|| Resp::error(404, "the data of that round does not have this symbol"), |v| Resp::json(200, &v))
}

// ── settlement, context of a trade ──
/// Trades of that settlement. None without a settlement; a settlement without its trade file is an error.
fn trades_of(cx: &Ctx, snap: &Value) -> Res<Option<Vec<settled::Row>>> {
    if snap.is_null() { return Ok(None) }
    let day = snap["date"].as_str().ok_or("the settlement has no date")?;
    let t = std::fs::read_to_string(cx.root.join(format!("reports/settlement/{day}/trades_crypto.csv"))).map_err(|e| { eprintln!("settled trades {day}: {e}"); format!("could not read the trade file of settlement {day}") })?;
    settled::csv(&t).map(Some)
}
fn replay(cx: &Ctx, plan: &str, coin: &str, candles: bool) -> Res<Value> {
    let snap = led::settlement(cx)?;
    let t = trades_of(cx, &snap)?.ok_or("no settlement — at-ops settle")?;
    let e = settled::engine(&t, plan, coin)?;
    let (tf, apr) = (strategy::tf(e), config(cx)?["account"]["floor_apr_annual"].as_f64().unwrap_or(0.0));      // setting not written = no interest (the engine's rule)
    let bars = candles.then(|| -> Res<Vec<Candle>> {
        if !plain(coin, b"", 20) { return Err("odd symbol name".into()) }
        let f = if strategy::venue(e) == "okx" { format!("OKX_{coin}_USDT_SWAP_{}.parquet", tf.to_uppercase()) } else { format!("{coin}USDT_{tf}.parquet") };
        read_candles(&cx.root.join("data/ohlcv").join(&f)).and_then(|b| if b.is_empty() { Err("empty file".into()) } else { Ok(b) }).map_err(|e| { eprintln!("backtest bars: {e}"); format!("could not read the bar file {f}") })
    });
    let (bars, lost) = match bars { Some(Err(e)) => (None, Some(e)), b => (b.and_then(Res::ok), None) };
    let mut v = settled::replay(&t, &snap, e, coin, bars.as_deref(), apr)?;
    if let Some(e) = lost { v["candles_error"] = json!(e) }      // trades and results are right without the bars
    Ok(v)
}
/// The first bar file that exists. held = only one that covers all of this time. None fits = no bars, and the caller writes why.
fn first_bars(cx: &Ctx, l: &[(String, f64)], held: Option<(f64, f64)>) -> Res<(Vec<Candle>, f64)> {
    for (f, tf) in l {
        let p = cx.root.join("data").join(f);
        if !p.exists() { continue }
        let b = read_candles(&p)?;
        if held.is_none_or(|at| context::covers(&b, *tf, at)) { return Ok((b, *tf)) }
    }
    Ok((vec![], 86_400.0))
}
fn context(cx: &Ctx, q: &Req, _: &[&str]) -> Resp {
    let (Some(e), Some(at)) = (q.arg("engine"), q.arg("opened_at")) else { return Resp::error(400, "engine and opened_at are needed") };
    let make = || -> Res<Option<Value>> {
        // Several may open at the same time (listing events, ETFs) → chosen by symbol
        let r = rows(&led::main_db(cx)?, "SELECT symbol, opened_at, closed_at, metadata FROM trades WHERE engine = ?1 AND substr(opened_at, 1, 19) = ?2 AND (?3 IS NULL OR symbol = ?3) ORDER BY id LIMIT 1", (e, at.get(..19).unwrap_or(at), q.arg("symbol")))?;
        let Some(r) = r.first() else { return Ok(None) };
        let (md, coin) = (meta(&r["metadata"]), r["symbol"].as_str().unwrap_or(""));
        if !plain(coin, b"", 20) { return Err("odd symbol name".into()) }
        let t = |k: &str| -> Res<f64> { Ok(at_runtime::replay::parse_iso(r[k].as_str().unwrap_or(""))? as f64 / 1e6) };
        let days = |c: &str| vec![(format!("ohlcv/{c}USDT_1d.parquet"), 86_400.0), (format!("futures/{c}USDT_1d_fut.parquet"), 86_400.0)];
        let mut fine = vec![(format!("ohlcv/{coin}USDT_1h.parquet"), 3600.0)];
        if at_engines::registry::of_engine(e).is_some_and(|s| s.screen.is_some_and(|c| c.venue == "okx") && e[s.decl.id.len()..].starts_with("_okx")) {      // an OKX strategy's engine on OKX: its 2-hour perp bars
            fine.insert(0, (format!("ohlcv/OKX_{coin}_USDT_SWAP_2H.parquet"), 7200.0)) }
        fine.extend(days(coin));
        let at = (t("opened_at")?, t("closed_at")?);
        let mut out = json!({});
        let mut get = |k: &str, what: String, l: &[(String, f64)], held: Option<(f64, f64)>| {
            let r = first_bars(cx, l, held).map_err(|e| { eprintln!("trade context: {e}"); format!("{what} — could not read the file") }).and_then(|b| if b.0.is_empty() { Err(format!("{what} — none found")) } else { Ok(b) });
            told(&mut out, k, r).unwrap_or((vec![], 86_400.0))
        };
        let ((day, _), (btc, _)) = (get("market_error", format!("{coin} daily bars"), &days(coin), None), get("btc_error", "BTC daily bars".into(), &days("BTC"), None));
        let (bars, tf) = get("path_error", format!("{coin} bars that cover the whole holding"), &fine, Some(at));
        out["context"] = context::trade(&md, at, &day, &btc, &bars, tf);
        out["entry_state"] = md["entry_state"].clone();
        for (k, head) in [("market_error", ""), ("btc_error", "btc_")] { if out[k].is_null() && out["context"][format!("{head}ret7_pct")].is_null() { out[k] = json!("daily bars at the entry are missing or cut off") } }
        Ok(Some(out))
    };
    match make() { Ok(Some(v)) => Resp::json(200, &v), Ok(None) => Resp::error(404, "trade_not_found"), Err(e) => Resp::error(503, &e) }
}

/// What `at-lab judge` said (reports/judge), the newest first. A file that is not a whole verdict is told, not left out.
fn verdicts(cx: &Ctx) -> Res<Value> {
    let whole = |j: &Value| ["name", "what", "set", "venue", "market", "target", "tf", "day", "seen_to"].iter().all(|k| j[*k].is_string()) && j["tried"].is_u64() && ["pass", "caution", "fail", "unknown"].iter().any(|v| j["verdict"] == *v)
        && j["axes"].as_array().is_some_and(|l| !l.is_empty() && l.iter().all(|a| ["name", "value", "rule"].iter().all(|k| a[*k].is_string()) && ["pass", "caution", "fail", "unknown"].iter().any(|v| a["result"] == *v) && (a["counts"].is_null() || a["counts"].is_boolean())))      // before 2027-01-02 every check counted
        && (j["notes"].is_null() || j["notes"].as_array().is_some_and(|l| l.iter().all(|n| ["name", "value", "rule"].iter().all(|k| n[*k].is_string()))));      // verdicts from before 2026-12-31 have none
    let mut out: Vec<Value> = files(&cx.root.join("reports/judge"), ".json")?.iter().filter_map(|f| match json_file(f) { Ok(None) => None, Ok(Some(mut j)) if whole(&j) => { j["file"] = json!(name(f).trim_end_matches(".json")); Some(j) } _ => Some(json!({"name": name(f).trim_end_matches(".json"), "error": "could not read the verdict file"})) }).collect();
    out.sort_by(|a, b| b["day"].as_str().cmp(&a["day"].as_str()));
    Ok(json!({"verdicts": out}))
}

/// List of Pine results made by a command on the host. No script is run here.
fn pine(cx: &Ctx) -> Res<Value> {
    let d = cx.root.join("reports/pine");
    let list = |f: &str| rows_in(&d.join(f), || format!("{f} is broken"));
    let mut out: Vec<Value> = vec![];
    for dir in files(&d, "")?.iter().filter(|p| p.is_dir()) { for f in files(dir, ".json")? {
        let tag = name(&f).trim_end_matches(".json");
        if tag.ends_with("_capture") || tag.ends_with("_events") { continue }
        let j = match json_file(&f) { Ok(Some(j)) if j.is_object() => j, Ok(None) => continue, _ => { out.push(json!({"script": name(dir), "tag": tag, "error": "could not read the result file", "reject": []})); continue } };      // None = deleted while the list was read
        out.push(json!({"script": name(dir), "tag": tag, "file": j["script"], "coin": j["coin"], "interval": j["interval"], "market": j["market"], "made_at": j["made_at"], "reject": j["reject"].as_array().cloned().unwrap_or_default(), "n": j["detail"]["n"], "pnl_usd": j["detail"]["pnl_usd"]}));
    } }
    let watch: Vec<Value> = list("watch.json")?.iter().map(|w| json!({"script": w["script"].as_str().unwrap_or("").rsplit('/').next(), "coin": w["coin"], "interval": w["interval"], "market": w["market"]})).collect();      // folder names of the Mac are not sent out
    Ok(json!({"results": out, "watch": watch, "alert_log": list("alert_log.json")?.iter().rev().take(20).collect::<Vec<_>>()}))
}

// ── equity curve, alerts ──
fn snapshots(cx: &Ctx, e: &str, limit: u32) -> Res<Value> {
    let c = led::main_db(cx)?;
    let mut s = if has(&c, "equity_snapshots")? { rows(&c, "SELECT at, capital, unrealized, equity, reason FROM equity_snapshots WHERE engine = ? ORDER BY at DESC LIMIT ?", (e, limit))? } else { vec![] };
    s.reverse();
    // rows left at switching off and rows without a value (empty equity) stay out of the metrics
    let daily = s.iter().filter(|r| r["reason"] == "daily").filter_map(|r| Some((r["at"].as_str().unwrap_or(""), r["equity"].as_f64()?))).map(|(t, v)| Ok((at_runtime::replay::parse_iso(t).map_err(|_| format!("odd time in the capital record: {t}"))? as f64 / 1e6, v))).collect::<Res<Vec<_>>>()?;
    Ok(json!({"metrics": calc::curve_metrics(&daily), "series": arr(s)}))
}
/// A list file. None = empty; there but broken = an error.
fn rows_in(p: &Path, why: impl Fn() -> String) -> Res<Vec<Value>> { match json_file(p) { Ok(None) => Ok(vec![]), Ok(Some(Value::Array(l))) => Ok(l), _ => Err(why()) } }
/// Every price alert that is set. Empty only when there is no file — read as empty, a broken file would be overwritten by the next save and every alert lost.
pub fn alerts(cx: &Ctx) -> Res<Vec<Value>> {
    rows_in(&cx.root.join("data/price_alerts.json"), || "the alert file (price_alerts.json) is broken — until it is repaired or moved no alert rings and none can be added".into())
}

// ── chart screen ──
/// The strategies on the chart. The choices appear in this order, so it is joined as text (a JSON object would be sorted by name).
fn strategies(cx: &Ctx) -> Res<Resp> {
    let (cfg, c) = (config(cx)?, led::main_db(cx)?);
    let seats = led::roster(cx, &c)?;
    let mut out: Vec<(String, Value)> = vec![];
    for p in PLANS.iter() {
        if cfg[p.id].is_null() && at_engines::plugins::find(p.id).is_some() { continue }      // a strategy file nobody switched on is a candidate, not a strategy of this account
        let mut why = json!({});
        let mut coins = told(&mut why, "error", p.coins(&cfg)).unwrap_or_default();
        if coins.is_empty() {
            // A strategy without fixed symbols (new listings) = what it holds and what it traded within 90 days
            for r in rows(&c, "SELECT engine, symbol, opened_at FROM open_positions UNION ALL SELECT engine, symbol, opened_at FROM trades WHERE closed_at >= ? ORDER BY opened_at DESC", [cx.ago(90.0 * 86_400.0)])? {
                let s = r["symbol"].as_str().unwrap_or("").to_string();
                if r["engine"].as_str().and_then(strategy::of).is_some_and(|x| x.id == p.id) && !coins.contains(&s) { coins.push(s) }
            }
        }
        if coins.is_empty() { coins.push("BTC".into()) }      // the chart needs one symbol to open with
        let mut row = json!({"interval": p.interval, "preset": p.preset, "watchlist": coins, "view": if p.hedge() { "split" } else { "single" }, "exchange": if p.hedge() { Value::Null } else { json!(p.venue) }, "exchange_locked": true, "operating": seats.iter().any(|s| s.strategy == p.id && s.ok)});
        if !why["error"].is_null() { row["error"] = why["error"].take() }
        out.push((p.id.into(), row));
    }
    let stock = |coins: Vec<String>, on: bool| json!({"interval": "1d", "watchlist": coins, "view": "single", "exchange": "equity", "exchange_locked": true, "operating": on});
    // A strategy that names its symbols one by one (equity_symbol) has no list
    let own = |s: &str, why: &mut Value| if cfg["equity"][s]["symbols"].is_null() && cfg["equity"][s]["equity_symbol"].is_string() { vec![] } else { told(why, "error", strategy::list(&cfg, &["equity", s, "symbols"])).unwrap_or_default() };
    // the stock chart = the stocks the registry collects + what the stock strategies read
    let mut lost = json!({});
    let mut all: Vec<String> = told(&mut lost, "error", registered_stocks(&cx.root.join("config/instruments.yaml"))).unwrap_or_default().iter().map(|(p, base)| p.symbol(base)).collect();
    for s in seats.iter().filter(|s| s.aux) { all.extend(own(&s.strategy, &mut lost)); all.extend(cfg["equity"][&s.strategy]["equity_symbol"].as_str().map(String::from)) }
    let once = |l: Vec<String>| { let mut seen = HashSet::new(); l.into_iter().filter(|s| seen.insert(s.clone())).collect::<Vec<_>>() };
    let all = once(all);
    for s in seats.iter().filter(|s| s.aux) {
        let mut why = json!({});
        let mut l = own(&s.strategy, &mut why);
        let st = told(&mut why, "error", led::stock_state(s.state.as_ref())).unwrap_or(Value::Null);
        l.extend(st["shares"].as_object().into_iter().flatten().filter(|x| x.1.as_f64() != Some(0.0)).map(|x| x.0.clone()));
        l.extend(st["trades"].as_array().into_iter().flatten().rev().filter_map(|t| t["ticker"].as_str().map(String::from)));
        let mut row = stock(if l.is_empty() { all.clone() } else { once(l) }, s.ok);
        if !why["error"].is_null() { row["error"] = why["error"].take() }
        out.push((s.strategy.clone(), row));
    }
    let mut row = stock(all, false);
    if !lost["error"].is_null() { row["error"] = lost["error"].take() }
    out.push(("stocks".into(), row));
    let text: Vec<String> = out.iter().map(|(k, v)| format!("{}:{v}", json!(k))).collect();
    Ok(Resp { status: 200, headers: vec![("Content-Type", "application/json".into())], body: Body::Bytes(format!("{{{}}}", text.join(",")).into_bytes()) })
}

/// Holdings (state file) and trades of a stock strategy.
fn stock_view(s: &Seat, from: &str) -> Res<Value> { Ok(calc::equity(&led::stock_state(s.state.as_ref())?, &s.engine, from)) }
/// Adds the price now to holdings. Stocks = last daily close, coins = present price of the symbol really traded (without an order row the field is left out → the screen uses the value it knows).
fn stock_held(cx: &Ctx, s: &Seat) -> Res<Vec<Value>> { Ok(stock_view(s, "")?["positions"].as_array().into_iter().flatten().map(|p| { let mut p = p.clone(); let px = led::last_close(cx, p["symbol"].as_str().unwrap_or("")); p["mark"] = json!(told(&mut p, "price_error", px)); p["exchange"] = json!("equity"); p }).collect()) }
fn coin_held(cx: &Ctx, c: &Connection) -> Res<Vec<Value>> {
    let r = rows(c, "SELECT engine, position_id, symbol, trade_type, size_usd, opened_at, engine_state FROM open_positions ORDER BY opened_at DESC", [])?;
    let px = led::prices(cx, c, &r.iter().map(|x| x["position_id"].clone()).collect::<Vec<_>>())?;
    let mut l: Vec<Value> = r.iter().map(|x| {
        let mut p = calc::position(x);
        if p["side"] == "?" && x["trade_type"] == "hedged_kimp" { p["side"] = json!("both ways") }
        if let Some(v) = px.get(x["position_id"].as_str().unwrap_or("")) { p["mark"] = json!(told(&mut p, "price_error", v.clone())) }
        p
    }).collect();
    led::exits(cx, &mut l);
    Ok(l)
}
/// All holdings. When one stock wallet cannot be read the rest show and the reason stays in positions_error (the screen reads `error` as 'everything failed').
fn held(cx: &Ctx) -> Res<Value> {
    let c = led::main_db(cx)?;
    let (mut l, mut out) = (coin_held(cx, &c)?, json!({}));
    for s in led::roster(cx, &c)?.iter().filter(|s| s.aux) { l.extend(told(&mut out, "positions_error", stock_held(cx, s).map_err(|e| format!("{}: {e}", s.label))).into_iter().flatten()) }
    out["positions"] = json!(l);
    Ok(out)
}
fn is_plan(e: &Value, plan: &str) -> bool { e.as_str().and_then(strategy::of).is_some_and(|p| p.id == plan) }
fn trades(cx: &Ctx, plan: &str, coin: &str, limit: usize) -> Res<Vec<Value>> {
    let c = led::main_db(cx)?;
    if let Some(s) = led::roster(cx, &c)?.iter().find(|s| s.aux && s.strategy == plan) {
        // There are only orders, no such thing as an exit — time closed and profit stay empty
        let v = stock_view(s, "")?;
        let mut t: Vec<Value> = v["trades"].as_array().into_iter().flatten().filter(|t| t["symbol"] == coin).take(limit).cloned().collect();
        for x in &mut t { x["engine"] = json!(s.engine); x["closed_at"] = Value::Null }
        t.reverse();
        return Ok(t);
    }
    Ok(rows(&c, "SELECT engine, symbol, trade_type, opened_at, closed_at, size_usd, pnl_usd, metadata FROM trades WHERE symbol = ? ORDER BY closed_at DESC", [coin])?.iter().filter(|r| is_plan(&r["engine"], plan)).take(limit).map(|r| { let mut t = calc::trade(r); t["trade_type"] = r["trade_type"].clone(); t }).collect())
}
fn live_state(cx: &Ctx, plan: &str, coin: &str) -> Res<Value> {
    let c = led::main_db(cx)?;
    if let Some(s) = led::roster(cx, &c)?.iter().find(|s| s.aux && s.strategy == plan) { return Ok(json!({"positions": stock_held(cx, s)?.into_iter().filter(|p| p["symbol"] == coin).collect::<Vec<_>>(), "realized_pnl_usd": null})) }
    let sum: f64 = rows(&c, "SELECT engine, SUM(pnl_usd) AS pnl FROM trades WHERE symbol = ? AND closed_at >= ? GROUP BY engine", [coin, SINCE])?.iter().filter(|r| is_plan(&r["engine"], plan)).filter_map(|r| r["pnl"].as_f64()).sum();
    Ok(json!({"positions": coin_held(cx, &c)?.into_iter().filter(|p| p["symbol"] == coin && is_plan(&p["engine"], plan)).collect::<Vec<_>>(), "realized_pnl_usd": round(sum, 2)}))
}

/// Strategy names for every screen text that carries one: name as the server writes it → language code → name. Only from the registrations — a language pack never holds a strategy's name.
fn names() -> Value {
    let own = |a: &[(&str, &str, &str, &str)]| a.iter().filter(|a| !a.3.is_empty()).map(|a| (a.0.to_string(), json!(a.3))).collect::<serde_json::Map<_, _>>();
    Value::Object(at_engines::registry::strategies().iter().map(|s| (s.decl.label.to_string(), Value::Object(own(s.about)))).filter(|(_, by)| by != &json!({}))
        .chain([("manual paper orders".to_string(), json!({"ko": "수동 모의 주문"}))]).collect())      // no strategy, but named inside texts like one
}

/// A registered strategy's description per screen language (language code → [one line, a few sentences, the strategy's name or ""]); null when it has none.
fn about(group: &str) -> Value {
    match at_engines::registry::find(group).map(|s| s.about).filter(|a| !a.is_empty()) {
        Some(a) => Value::Object(a.iter().map(|(lang, short, long, name)| (lang.to_string(), json!([short, long, name]))).collect()),
        None => Value::Null,
    }
}
