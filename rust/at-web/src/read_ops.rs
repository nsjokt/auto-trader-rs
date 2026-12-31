//! Addresses that read the state of operation: used by the operations screen and the messenger. All read only.
use crate::calc::{ops as calc, round};
use crate::ctx::{config, each, files, json_file, name, stamp, told, Ctx};
use crate::ledger::{self as led, arr, has, one, open, rows, judges, REAL};
use crate::read_board::{badge, manual_file, mtime, parity, positions};
use crate::read_ledger::{int, lines, ok};
use crate::route::{get, Route, Weight::Light};
use at_data::httpd::Resp;
use at_runtime::{data::Res, replay::parse_iso};
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};

pub const ROUTES: &[Route] = &[
    get("/api/v2/ops", Light, |cx, _, _| ok(cx.memo.get(cx, "ops", 10.0, || Ok(ops(cx))))),
    get("/api/health/full", Light, |cx, _, _| Resp::json(200, &health(cx))),
    get("/api/engines", Light, |cx, _, _| ok(led::main_db(cx).and_then(|c| engines(&c)).map(|e| json!({"count": e.len(), "engines": arr(e)})))),
    get("/api/instances/full", Light, |cx, _, _| Resp::json(200, &recent(cx).map_or_else(|e| json!({"recent_trades": [], "trades_error": e}), |t| json!({"recent_trades": t})))),
    get("/api/validated_combos", Light, |cx, q, _| Resp::json(200, &combos(cx, q.arg("strategy")).unwrap_or_else(|e| json!({"combos": [], "error": e})))),
    get("/api/events", Light, |cx, q, _| match int(q, "limit") { Ok(n) => ok(events(cx, n.unwrap_or(50).min(500))), Err(r) => r }),
    get("/api/risk", Light, |cx, _, _| Resp::json(200, &risk(cx).unwrap_or_else(|e| json!({"error": e})))),
    get("/api/reconciliation", Light, |cx, _, _| Resp::json(200, &reconcile(cx))),
];

const DAY: f64 = 86_400.0;

/// A state file of another program as it is. No file = {available: false}; there but unreadable = the reason (error) too.
fn file(cx: &Ctx, f: &str) -> Value {
    match json_file(&cx.root.join("data").join(f)) { Ok(Some(mut v)) if v.is_object() => { v["available"] = json!(true); v } Ok(None) => json!({"available": false}), Ok(_) => json!({"available": false, "error": format!("{f} has an odd shape")}), Err(e) => json!({"available": false, "error": e}) }
}
fn margin(cx: &Ctx) -> Value {
    let mut v = file(cx, "margin_status.json");
    v["age_s"] = json!(v["updated_at"].as_str().and_then(|t| parse_iso(t).ok()).map(|us| cx.now() - us as f64 / 1e6));      // unknown time → red (calc::margin)
    v
}
fn feed(cx: &Ctx) -> Value { cx.md("/status", 5, &[]).and_then(|s| calc::feed(&s, &cx.md("/venues", 5, &[])?)).unwrap_or_else(|e| json!({"ok": false, "reason": e})) }

// ── ledger ──
fn engines(c: &Connection) -> Res<Vec<Map<String, Value>>> {
    if !has(c, "engine_control")? { return Ok(vec![]) }
    rows(c, "SELECT engine_name, strategy_type, exchange, coin, interval, active, effective_active, paused_at, paused_reason, circuit_breaker_count, last_event_at, updated_at FROM engine_control ORDER BY strategy_type, engine_name", [])
}
fn recent(cx: &Ctx) -> Res<Value> { Ok(arr(rows(&led::main_db(cx)?, &format!("SELECT closed_at, engine, symbol, pnl_usd FROM trades WHERE {REAL} ORDER BY id DESC LIMIT 20"), [])?)) }
fn events(cx: &Ctx, n: u32) -> Res<Value> {
    let c = led::main_db(cx)?;
    let l = if has(&c, "events")? { rows(&c, "SELECT timestamp, severity, engine, event_type, message FROM events ORDER BY id DESC LIMIT ?", [n])? } else { vec![] };
    Ok(json!({"count": l.len(), "events": arr(l)}))
}
fn start_capital(cx: &Ctx) -> Res<f64> { config(cx)?["account"]["initial_capital_usd"].as_f64().ok_or("the config has no starting capital".into()) }
fn risk(cx: &Ctx) -> Res<Value> {
    let c = led::main_db(cx)?;
    let count = |by: &str, back: f64| -> Res<Vec<(String, i64)>> {
        if !has(&c, "risk_blocks")? { return Ok(vec![]) }
        Ok(rows(&c, &format!("SELECT {by} AS k, COUNT(*) AS n FROM risk_blocks WHERE blocked_at >= ? GROUP BY {by} ORDER BY n DESC, k"), [cx.ago(back)])?.iter().map(|r| (r["k"].as_str().unwrap_or("?").to_string(), r["n"].as_i64().unwrap_or(0))).collect())
    };
    let (day, now) = (count("layer", DAY)?, count("layer", 300.0)?);
    let sum = |l: &[(String, i64)]| l.iter().map(|x| x.1).sum::<i64>();
    let table = |l: &[(String, i64)]| Value::from(l.iter().map(|(k, n)| (k.clone(), json!(n))).collect::<Map<_, _>>());
    let (cap, start) = (one(&c, "SELECT capital_after FROM trades ORDER BY id DESC LIMIT 1", [])?.as_f64(), start_capital(cx)?);
    Ok(json!({"by_layer_24h": table(&day), "by_layer_5m": table(&now), "total_blocks_24h": sum(&day), "total_blocks_5m": sum(&now), "top_engines_24h": count("engine", DAY)?.iter().take(5).map(|(e, n)| json!({"engine": e, "count": n})).collect::<Vec<_>>(),
        "capital": cap.map(|c| round(c, 2)), "initial_capital": start, "drawdown_pct": cap.map(|c| round((c - start) / start * 100.0, 2))}))
}
/// The ledger's sum of profit beside the paper wallets.
fn reconcile(cx: &Ctx) -> Value {
    let book = || -> Res<Value> {
        let (c, start) = (led::main_db(cx)?, start_capital(cx)?);
        let t = rows(&c, "SELECT COUNT(*) AS n, COALESCE(SUM(pnl_usd), 0.0) AS pnl, COALESCE(SUM(CASE WHEN trade_type = 'floor' THEN pnl_usd END), 0.0) AS interest FROM trades", [])?;
        let pnl = round(t[0]["pnl"].as_f64().unwrap_or(0.0), 4);
        Ok(json!({"initial_capital": start, "closed_pnl_total": pnl, "n_closed_trades": t[0]["n"], "risk_capital": round(start + pnl, 4), "interest": round(t[0]["interest"].as_f64().unwrap_or(0.0), 4), "active_positions_db": arr(rows(&c, "SELECT engine, symbol, size_usd FROM open_positions", [])?)}))
    };
    // A missing wallet is not read as an empty one
    let paper = || -> Res<(Map<String, Value>, bool)> {
        let c = open(&cx.root.join("data/paper_state.db"), 5.0)?.ok_or("no wallet file: paper_state.db")?;
        let (mut out, mut bad) = (Map::new(), false);
        for r in rows(&c, "SELECT state_key, state_json FROM paper_state ORDER BY rowid", [])? {
            let s = serde_json::from_str::<Value>(r["state_json"].as_str().unwrap_or("")).ok().filter(|s| s["balances"].is_object() && s["short_positions"].as_object().is_none_or(|m| m.values().all(|p| p["margin_used"].is_number())));      // a wallet that cannot be read stays as parse_error
            bad |= s.is_none();
            out.insert(r["state_key"].as_str().unwrap_or("?").into(), s.map_or(json!({"parse_error": true}), |s| {
                let short: Vec<&Value> = s["short_positions"].as_object().into_iter().flat_map(|m| m.values()).collect();
                json!({"balances": s["balances"], "n_short_positions": short.len(), "short_positions_margin_used": short.iter().filter_map(|p| p["margin_used"].as_f64()).sum::<f64>() + 0.0})
            }));
        }
        Ok((out, bad))
    };
    let (b, p) = (book(), paper());
    let note = match (&b, &p) {
        (Ok(b), Ok((_, false))) => format!("{} trades closed, total P&L ${:+.2}, {} held", b["n_closed_trades"], b["closed_pnl_total"].as_f64().unwrap_or(0.0), b["active_positions_db"].as_array().map_or(0, Vec::len)),
        _ => "could not read the ledger or the wallet, so whether they match is unknown".into(),
    };
    let mut v = b.unwrap_or_else(|e| json!({"trades_error": e}));
    match p { Ok((l, _)) => v["paper_balances"] = l.into(), Err(e) => { v["paper_balances"] = json!({}); v["paper_error"] = json!(e) } }
    v["note"] = json!(note);
    v
}
/// Tested combinations — without those marked deprecated or rejected (12-27 review 18: nine of the top ten of !sim_results were deprecated). Descriptions (quotes over several lines) are a syntax our YAML reader does not know, so only lines of the fields the screen reads are kept.
fn combos(cx: &Ctx, strategy: Option<&str>) -> Res<Value> {
    let bad = |e: String| { eprintln!("validated list: {e}"); "could not read the validated list (validated_combos.yaml)".to_string() };
    let t = std::fs::read_to_string(cx.root.join("config/validated_combos.yaml")).map_err(|e| bad(e.to_string()))?;
    let keep = |l: &&str| *l == "combos:" || l.strip_prefix("- ").or(l.strip_prefix("  ")).and_then(|r| r.split_once(':')).is_some_and(|(k, _)| ["strategy", "exchange", "coin", "interval", "calmar", "mdd_pct", "win_rate", "source", "deprecated", "rejected"].contains(&k));
    let v = at_runtime::yaml::parse(&t.lines().filter(keep).collect::<Vec<_>>().join("\n")).map_err(bad)?;
    let l: Vec<&Value> = v["combos"].as_array().ok_or_else(|| bad("not a list".into()))?.iter().filter(|c| c["deprecated"] != true && c["rejected"] != true && strategy.is_none_or(|s| s.is_empty() || c["strategy"] == s)).collect();
    Ok(json!({"combos": l}))
}

// ── is it alive ──
/// The state the desk (alerts, account watch, heartbeat) writes every 10 s: (seconds ago, problem). Nobody takes over a duty it has dropped.
pub(crate) const DESK_S: f64 = 120.0;
pub(crate) fn desk(cx: &Ctx) -> (Option<f64>, Vec<String>) {
    let d = match json_file(&cx.root.join("data/desk.status.json")) { Ok(d) => d.unwrap_or(Value::Null), Err(e) => return (None, vec![e]) };
    let mut l: Vec<String> = [("tell", "alerts"), ("account", "account watch"), ("alive", "sign of life")].iter().filter(|(k, _)| !d["held"].as_array().is_some_and(|h| h.contains(&json!(k)))).map(|(_, n)| format!("no program holds this job: {n}")).collect();
    l.extend(d["errors"].as_object().into_iter().flatten().map(|(k, e)| format!("{k}: {}", e.as_str().unwrap_or("?"))));
    (d["now"].as_f64().map(|t| (cx.now() - t).round()), l)
}
/// State of every engine, stocks and manual orders included.
pub(crate) fn seats(cx: &Ctx) -> Res<BTreeMap<String, Value>> {
    let mut l = led::status(cx)?;
    if manual_file(cx, "manual.spec.json").exists() { let d = json_file(&manual_file(cx, "manual.status.json")).map(|d| d.unwrap_or(json!({"fault": "no status file"}))).unwrap_or_else(|e| json!({"fault": e})); l.insert("manual paper orders".into(), led::aged(cx, d)); }
    Ok(l)
}
/// Alerts an engine left within 24 hours (the last 10 per engine are kept), errors still going on · engines whose state cannot be read.
fn errors(cx: &Ctx) -> (Vec<String>, Vec<String>) {
    let (specs, mut lost) = led::specs(cx);
    let live = match seats(cx) { Ok(l) => l, Err(e) => { lost.push(e); return (vec![], lost) } };
    lost.extend(specs.keys().filter(|e| !live.contains_key(*e)).cloned());
    if live.is_empty() { lost.push("all".into()) }
    let mut l: Vec<(f64, String)> = vec![];
    for (e, d) in &live {
        for n in d["notes"].as_array().into_iter().flatten() { if let (Some(t), Some(m)) = (n[0].as_f64(), n[1].as_str()) { if cx.now() - t <= DAY { l.push((t, format!("{e}: {m}"))) } } }
        if let Some(f) = d["fault"].as_str() { l.push((cx.now(), format!("{e}: new entries stopped — {f}"))) }
    }
    l.sort_by(|a, b| a.0.total_cmp(&b.0));
    (l.into_iter().map(|(t, m)| format!("{}Z {m}", stamp(t))).collect(), lost)
}
fn health(cx: &Ctx) -> Value {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty()).unwrap_or("unknown".into());
    let (age, issues) = desk(cx);
    let sha = env("GIT_SHA");
    let mut h = json!({"runtime": if std::path::Path::new("/.dockerenv").exists() { "docker" } else { "bare-metal" }, "bot": {}, "engines": [], "capital": null, "positions": [], "trades_today": {"count": null, "pnl_usd": null},
        "processes": {"bot": {"alive": age.is_some_and(|a| a <= DESK_S), "age_s": age, "issues": issues}, "dashboard": {"alive": true}},
        "identity": {"short_sha": sha.get(..8).filter(|_| sha != "unknown").unwrap_or(&sha), "sha": sha, "env": Some(env("APP_ENV")).filter(|v| v != "unknown").unwrap_or_else(|| env("AT_ENV")), "hostname": env("HOSTNAME"), "image_tag": env("IMAGE_TAG"), "build_time": env("BUILD_TIME")}});
    let book = |h: &mut Value| -> Res<()> {
        let c = led::main_db(cx)?;
        let e = engines(&c)?;
        h["engines"] = arr(e);
        h["capital"] = json!(one(&c, "SELECT capital_after FROM trades ORDER BY closed_at DESC, id DESC LIMIT 1", [])?.as_f64().map(|v| round(v, 2)));
        let t = rows(&c, &format!("SELECT COUNT(*) AS n, COALESCE(SUM(pnl_usd), 0.0) AS pnl FROM trades WHERE closed_at >= ? AND {REAL}"), [cx.ago(DAY)])?;
        h["trades_today"] = json!({"count": t[0]["n"], "pnl_usd": round(t[0]["pnl"].as_f64().unwrap_or(0.0), 2)});
        Ok(())
    };
    if let Err(e) = book(&mut h) { h["trades_error"] = json!(e) }
    if let Some(c) = told(&mut h, "floor_error", config(cx)) { let apr = c["account"]["floor_apr_annual"].as_f64().unwrap_or(0.0); h["floor"] = json!({"enabled": apr > 0.0, "apr_pct": round(apr * 100.0, 2)}) }      // setting not written = no interest
    let text = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" · ");
    match positions(cx) {
        Ok(p) => {
            h["positions"] = p["coin"].as_array().into_iter().chain(p["equity"].as_array()).flatten().cloned().collect();
            for (k, from) in [("positions_error", "unread"), ("positions_note", "noted")] { let t = text(&p[from]); if !t.is_empty() { h[k] = json!(t) } }
        }
        Err(e) => h["positions_error"] = json!(e),
    }
    let (e, lost) = errors(cx);
    h["errors_24h_count"] = json!(e.len());
    h["errors_24h"] = json!(&e[e.len().saturating_sub(10)..]);
    if !lost.is_empty() { h["errors_error"] = json!(format!("engines whose status could not be read: {}", lost.join(", "))) }
    h
}

/// Job → a file that is changed at every run · unchanged for this long (hours) = stopped. No file = the log file named in the timetable (at-jobs).
pub const ARTIFACTS: &[(&str, &str, f64)] = &[
    ("collect_top_n", "data/universe/top_n_history.jsonl", 60.0), ("paritywatch", "results/parity/state.json", 1.0), ("evaluation_weekly", "", 400.0), ("evaluation_monthly", "", 1800.0),
    ("liqcollector", "data/liquidations/*.parquet", 48.0), ("obcollector", "data/orderbook/collector_status.json", 1.0),
    #[cfg(private)]
    crate::private::LISTING_JOB,
    ("US daily bars", "logs/equity_*.log", 100.0),      // the market data service writes one file per stock strategy each day the daily bars and the wallet are all there — with one strategy off the others still tell
];
/// Jobs without a file changed every time — a made-up threshold would always be red.
const UNSEEN: [&str; 2] = ["cleanup_events", "pricealert"];

/// Age (hours) of the newest matching file (with * in the name, all whose beginning and end match). None or an unreadable folder = None = 'unknown'.
fn newest(cx: &Ctx, signal: &str) -> Option<f64> {
    let p = cx.root.join(signal);
    let l = match name(&p).split_once('*') { Some((start, end)) => files(p.parent()?, end).ok()?.into_iter().filter(|f| name(f).starts_with(start)).collect(), None => vec![p.clone()] };      // files leaves the reason in the log
    l.iter().filter_map(|f| mtime(f)).max_by(f64::total_cmp).map(|t| (cx.now() - t) / 3600.0)
}
fn aged(age: Option<f64>, limit: f64, up: Option<f64>) -> Value { json!({"status": calc::verdict(age, limit, up), "age_h": age.map(|a| round(a, 1))}) }

fn fresh(cx: &Ctx) -> Value {
    let up = (cx.up)();
    let mut jobs = Map::new();
    for &(label, f, limit) in ARTIFACTS {
        let f = if f.is_empty() { at_jobs::sched::JOBS.iter().find(|j| j.label == label).map_or("", |j| j.log) } else { f };
        jobs.insert(label.into(), aged(newest(cx, f), limit, up));
    }
    for label in UNSEEN { jobs.insert(label.into(), json!({"status": "NOT_MONITORABLE"})); }
    json!({"unmanaged": unmanaged(cx).unwrap_or_else(|e| json!({"error": e})), "basiswatch": aged(newest(cx, "data/futures/basis_state.json"), 15.0, None), "jobs": jobs})
}
/// Engines with an open position whose stops and exits nobody watches. A paused engine still watches exits. An engine whose state file is gone is known from the holdings in the ledger.
fn unmanaged(cx: &Ctx) -> Res<Value> {
    let live = seats(cx)?;
    let mut held: Vec<String> = rows(&led::main_db(cx)?, "SELECT DISTINCT engine FROM open_positions", [])?.iter().filter_map(|r| Some(r["engine"].as_str()?.to_string())).collect();
    held.extend(live.iter().filter(|(_, d)| d["open"].as_array().is_some_and(|o| !o.is_empty())).map(|(e, _)| e.clone()));
    held.sort();
    held.dedup();
    let bad: Vec<String> = held.iter().filter_map(|e| Some(format!("{e}: {}", match live.get(e) {
        None => "no status file",
        Some(d) if d["state"].is_null() => d["fault"].as_str().unwrap_or("state unknown"),
        Some(d) if d["stale"] != false => "stopped",
        Some(d) => match d["state"].as_str() { Some("running" | "covering") => return None, s => s.unwrap_or("state unknown") },
    }))).collect();
    Ok(json!({"n": held.len(), "bad": bad}))
}

/// The first two symbols the Korea premium strategy looks at — (Upbit KRW − Binance × rate) ÷ (Binance × rate). Only symbols in the spec are asked for.
/// None = this copy has no such engine and never had one.
fn kimp(cx: &Ctx) -> Res<Option<calc::Kimps>> {
    let (specs, lost) = led::specs(cx);
    let Some(coins) = specs.values().find_map(|s| s["coins"].as_array().filter(|c| c.iter().any(|c| c["insts"]["up"].is_object()))) else { return if lost.is_empty() && !hedged(cx)? { Ok(None) } else { Err("no spec of a kimp engine".into()) } };
    let fx = cx.md("/fx", 5, &[])?;
    let old = fx["source"] == "parquet";
    let fx = fx["rate"].as_f64().filter(|r| *r > 0.0 && fx["source"] != "constant").ok_or("exchange rate not received")?;
    let px = |c: &Value, k: &str| cx.price(c["insts"][k]["id"].as_str().ok_or("the spec has no instrument id")?);
    let l = each(&coins[..coins.len().min(2)], |c| (c["name"].as_str().unwrap_or("?").to_string(), px(c, "up").and_then(|up| Ok(up / (px(c, "spot")? * fx) - 1.0))));
    if let Some(e) = l.iter().find_map(|x| x.1.as_ref().err()).filter(|_| l.iter().all(|x| x.1.is_err())) { return Err(e.clone()) }
    Ok(Some((l, old)))
}
/// Does the ledger know a two-market engine — listed, held or traded, now or once?
fn hedged(cx: &Ctx) -> Res<bool> {
    let c = led::main_db(cx)?;
    for (t, k) in [("engine_control", "engine_name"), ("deploy_roster", "engine_name"), ("open_positions", "engine"), ("trades", "engine")] {
        if has(&c, t)? && rows(&c, &format!("SELECT DISTINCT {k} AS engine FROM {t}"), [])?.iter().filter_map(|r| r["engine"].as_str()).any(|e| crate::ledger::retired(e) || at_engines::registry::of_engine(e).is_some_and(|s| s.decl.hedge())) { return Ok(true) }
    }
    Ok(false)
}
fn ops(cx: &Ctx) -> Value {
    let h = health(cx);
    let lost = |k: &str, s: &str, e: String| json!({"key": k, "section": s, "label": format!("{s} — could not check"), "level": "yellow", "detail": e, "at": null});
    let mut l = calc::timing(&file(cx, "exec_timing.json"), cx.now());
    l.push(calc::marketdata(&feed(cx)));
    l.push(calc::margin(&margin(cx)));
    l.extend(calc::bot(&h));
    l.extend(calc::fresh(&fresh(cx)));
    l.extend(calc::wallets(&file(cx, "wallet_status.json"), cx.now(), led::traded(cx).unwrap_or(true)));      // unknown whether it traded = the warning stays
    let judged: Vec<_> = judges(cx).into_iter().filter(|(e, _)| led::judge_on(cx, e)).collect();      // a file switched off is no fault
    let ran = |e: &str| led::judge_on(cx, e) && (!led::JUDGES.iter().any(|j| j.0 == e) || led::judge_ran(cx, e));      // an LLM ledger this copy never ran is no paused engine
    let desk = || -> Res<Vec<Value>> {
        let c = led::main_db(cx)?;
        let (seats, par) = (led::roster(cx, &c)?, parity(cx));      // even if the comparison cannot be read, the engines' running lines come
        let why: HashMap<String, Value> = engines(&c)?.into_iter().map(|r| (r["engine_name"].as_str().unwrap_or("").to_string(), r["paused_reason"].clone())).collect();
        Ok(lines(cx, &c, &seats)?.iter().filter(|e| ran(&e.engine)).flat_map(|e| calc::engine(&e.engine, &e.label, e.status, par.as_ref().map_or("error", |p| badge(p.get(&e.engine))), why.get(&e.engine).and_then(Value::as_str))).collect())
    };
    match desk() { Ok(d) => l.extend(d), Err(e) => l.push(lost("engines", "engine", e)) }
    l.extend(judged.iter().map(|(e, _)| if !ran(e) { let mut i = calc::judge(e, None, cx.now()); i["detail"] = json!(calc::NOT_HERE); i } else { match led::lines(&cx.root.join("data").join(e).join("judgments.jsonl")) { Ok(j) => calc::judge(e, j.last(), cx.now()), Err(x) => lost(&format!("judge:{e}"), "observation engine", x) } }));
    l.push(calc::kimp(&kimp(cx)));
    let l = calc::sorted(l);
    let n = |k: &str| l.iter().filter(|i| i["level"] == k).count();
    json!({"generated_at": cx.ago(0.0) + "Z", "counts": {"red": n("red"), "yellow": n("yellow"), "green": n("green"), "gray": n("gray")}, "items": l, "errors_24h": h["errors_24h"]})
}
