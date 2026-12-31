//! The 11 addresses that change something. Control (token) only writes switches and order requests; trading is the engine's. If anything is refused, tables and files stay as they were.
use crate::ctx::{config, files, Ctx};
use crate::ledger::{self as led, db_error, JUDGES};
use crate::read_board::{manual, manual_engine, manual_file, manual_spec, min_usd, positions, ON_WATCH};
use crate::read_ledger::{alerts, drawing, plain};
use crate::route::{Grade::{self, Control, Screen}, Route, Weight::{self, Light, Solo}};
use at_data::httpd::{Req, Resp};
use at_jobs::{brief, replace};
use at_runtime::{data::Res, ledger::MANUAL_SCHEMA, replay::iso_naive};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior::Immediate};
use serde_json::{json, Map, Value};
use std::fs::File;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::{Duration, Instant};

type Call = fn(&Ctx, &Req, &[&str]) -> Resp;
const fn post(path: &'static str, grade: Grade, weight: Weight, call: Call) -> Route { Route { method: "POST", path, grade, weight, call } }
pub const ROUTES: &[Route] = &[
    post("/api/v2/board/manual/order", Control, Light, order),
    post("/api/v2/board/entries/{act}", Control, Light, |cx, _, a| match a[0] { "stop" => set_state(cx, "REDUCING", "dashboard", "board stop", false), "resume" => set_state(cx, "ACTIVE", "dashboard", "board resume", false), _ => no(404, "bad_action") }),
    post("/api/v2/engines/{engine}/{act}", Control, Light, |cx, _, a| match a[1] { "pause" => set_engine(cx, a[0], false, "dashboard"), "resume" => set_engine(cx, a[0], true, ""), _ => no(404, "bad_action") }),
    post("/api/engines/{engine}/pause", Control, Light, |cx, q, a| set_engine(cx, a[0], false, q.arg("reason").unwrap_or("messenger"))),
    post("/api/engines/{engine}/resume", Control, Light, |cx, _, a| set_engine(cx, a[0], true, "")),
    post("/api/risk/state", Control, Light, risk_state),
    post("/api/report/run_now", Screen, Solo(409), report),
    post("/api/price_alert", Screen, Light, |cx, q, _| match alert(cx, q) { Ok(a) => Resp::json(200, &json!({"ok": true, "alert": a})), Err((code, e)) => no(code, &e) }),
    Route { method: "DELETE", path: "/api/price_alert/{id}", grade: Screen, weight: Light, call: |cx, _, a| match forget_alert(cx, a[0]) { Ok(true) => Resp::json(200, &json!({"ok": true})), Ok(false) => no(200, "no such alert"), Err(e) => no(200, &e) } },
    post("/api/tv/drawings", Screen, Light, draw),
    post("/api/assist/ui", Screen, Solo(429), assist),
];

fn no(code: u16, why: &str) -> Resp { Resp::json(code, &json!({"ok": false, "error": why})) }
fn body(q: &Req) -> Result<Map<String, Value>, Resp> { serde_json::from_slice(&q.body).map_err(|_| no(400, "the body is not a JSON table")) }
/// Without control characters such as line breaks, up to 200 characters.
fn clean(s: &str) -> String { s.chars().filter(|c| !c.is_control()).take(200).collect::<String>().trim().into() }
fn now_iso(cx: &Ctx) -> String { iso_naive((cx.now() * 1e6) as i64) }

/// Writes to an existing ledger in one transaction. Creates no file.
fn write<T>(p: &Path, job: impl FnOnce(&Transaction) -> rusqlite::Result<T>) -> Res<T> {
    let go = || { let mut c = Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?; c.busy_timeout(Duration::from_secs(5))?; let t = c.transaction_with_behavior(Immediate)?; let v = job(&t)?; t.commit()?; Ok(v) };
    go().map_err(|e| { db_error(e); "could not write to the ledger".into() })
}
/// The switch is already written. alive = is the engine that reads it alive (when its state cannot be read the answer says unknown).
fn switch(cx: &Ctx, what: Value, alive: Res<bool>) -> Resp {
    let note = match &alive { Ok(true) => "applied within about 10 seconds".to_string(), Ok(false) => "the engine is stopped — the switch is written and applies when the engine is back".into(), Err(e) => format!("the switch is written. Whether the engine is alive is unknown — {e}") };
    let mut v = json!({"ok": true, "engine_alive": alive.ok(), "note": note});
    v.as_object_mut().unwrap().extend(what.as_object().cloned().unwrap_or_default());
    for k in ["board top", "engines", "ops"] { cx.memo.forget(k) }
    Resp::json(200, &v)
}

// ── account state, engine switches ──
/// There is only one way out of a full halt (HALTED) set by a large drawdown: free = ACTIVE with a reason.
fn set_state(cx: &Ctx, to: &str, who: &str, why: &str, free: bool) -> Resp {
    let (why, at) = (clean(why), now_iso(cx));
    let halted = write(&cx.root.join("data/trades.db"), |t| {
        let now: Option<String> = t.query_row("SELECT trading_state FROM risk_state WHERE id = 1", [], |r| r.get(0)).optional()?;
        if now.as_deref() == Some("HALTED") && to != "HALTED" && !(free && to == "ACTIVE" && !why.is_empty()) { return Ok(true) }
        t.execute("INSERT INTO risk_state (id, trading_state, reason, updated_at, updated_by) VALUES (1, ?1, ?2, ?3, ?4) ON CONFLICT(id) DO UPDATE SET trading_state = ?1, reason = ?2, updated_at = ?3, updated_by = ?4", [to, &why, &at, who])?;
        Ok(false)
    });
    match halted {
        Err(e) => no(503, &e),
        Ok(true) if free && to == "ACTIVE" => no(400, "releasing a full stop (HALTED) needs a reason"),
        Ok(true) => no(409, "full stop (HALTED) — check the cause on the Checks page or in the messenger, then release it"),
        Ok(false) => switch(cx, json!({"state": to, "reason": why}), led::status(cx).map(|l| l.values().any(|d| d["stale"] == false))),
    }
}
fn risk_state(cx: &Ctx, q: &Req, _: &[&str]) -> Resp {
    let to = q.arg("state").unwrap_or("");
    if !["ACTIVE", "REDUCING", "HALTED"].contains(&to) { return no(400, "the state is ACTIVE, REDUCING or HALTED") }
    // The caller cannot decide who did it — so that nobody can pose as the bot or the drawdown watch
    let who: String = q.arg("updated_by").unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || ":_".contains(*c)).take(40).collect();
    set_state(cx, to, &format!("messenger:{who}"), q.arg("reason").unwrap_or(""), true)
}

/// A person's pause and resume. It makes no row for an engine that is not in the table — answering 'paused' for a name that does not exist would let the real strategy go on trading.
fn set_engine(cx: &Ctx, e: &str, on: bool, why: &str) -> Resp {
    let bot = |w: &str| ["drain:", "reconcile:", "circuit_breaker"].iter().any(|p| w.trim().to_lowercase().starts_with(p));      // marks the bot uses — written by a person, that strategy could not be switched on again
    let why = clean(why);
    if bot(&why) { return no(400, &format!("a pause reason that cannot be used: {}", why.chars().take(40).collect::<String>())) }
    if JUDGES.iter().any(|j| j.0 == e) || e.starts_with(led::FILES) { return no(409, &format!("{e} is a decision ledger that runs on its own on the Mac and does not follow pause and resume")) }
    match led::main_db(cx).and_then(|c| led::roster(cx, &c)) { Err(x) => return no(503, &x), Ok(s) => if s.iter().any(|s| s.aux && s.engine == e) { return no(409, &format!("{e} is a stock strategy and does not follow pause and resume")) } }
    let at = now_iso(cx);
    let refused = write(&cx.root.join("data/trades.db"), |t| {
        let row: Option<(i64, Option<String>)> = t.query_row("SELECT active, paused_reason FROM engine_control WHERE engine_name = ?", [e], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((active, was)) = row else { return Ok(Some(format!("no such strategy: {e}"))) };
        let was = was.filter(|_| active == 0).unwrap_or_default();
        if was.starts_with("reconcile:") { return Ok(Some(format!("an old strategy that does not run now: {e}"))) }
        if was.starts_with("drain:") { return Ok(Some(format!("a strategy switched off in the config that only closes: {e} — to switch it on, edit config.yaml and restart the bot"))) }
        if on { t.execute("UPDATE engine_control SET active = 1, paused_at = NULL, paused_reason = NULL, circuit_breaker_count = 0, updated_at = ? WHERE engine_name = ?", [&at[..], e])?; }
        else { t.execute("UPDATE engine_control SET active = 0, paused_at = ?1, paused_reason = ?2, updated_at = ?1 WHERE engine_name = ?3", [&at, &format!("manual:{why}"), e])?; }
        Ok(None)
    });
    match refused { Err(x) => no(503, &x), Ok(Some(x)) => no(409, &x), Ok(None) => switch(cx, json!({"engine": e, "action": if on { "resume" } else { "pause" }}), led::status(cx).map(|l| l.get(e).is_some_and(|d| d["stale"] == false))) }
}

// ── manual paper orders ──
/// Puts in one request. The same id sent again keeps the first one = pressed twice counts once. The engine judges balance and limits and fills the order.
fn order(cx: &Ctx, q: &Req, _: &[&str]) -> Resp {
    let b = match body(q) { Ok(b) => Value::Object(b), Err(r) => return r };
    let id = b["id"].as_str().unwrap_or("");
    if id.len() < 8 || !plain(id, b"-", 40) { return no(400, "no request number") }
    let (kind, eng) = (b["kind"].as_str().unwrap_or(""), manual_engine(cx));
    // Left to pile up, old orders would go out when the engine comes back. While covering, only closes
    let on: &[&str] = if kind == "close" { &ON_WATCH } else { &["running"] };
    if let Some(e) = eng["error"].as_str() { return no(503, &format!("state of the manual order engine unknown ({e}) — no orders are taken")) }
    if eng["stale"] != false || !on.iter().any(|s| eng["state"] == *s) { return no(503, "the manual order engine is not running — no orders are taken") }
    let (coin, side, pid) = (b["coin"].as_str(), b["side"].as_str(), b["position_id"].as_str());
    let (mut usd, mut stop) = (None, None);
    match kind {
        "open" => {
            let (Some(u), Some(s)) = (b["usd"].as_f64(), b["stop_pct"].as_f64()) else { return no(400, "amount and stop distance are numbers") };
            let (spec, seed) = match manual_spec(cx).and_then(|s| { let seed = s["seed_usd"].as_f64().ok_or("the spec for manual orders has no starting amount")?; Ok((s, seed)) }) { Ok(x) => x, Err(e) => return no(503, &format!("{e} — no orders are taken")) };      // closing is taken without a spec too
            let (Some(c), Some("long" | "short")) = (coin.filter(|c| spec["insts"].get(c).is_some()), side) else { return no(400, "check the symbol and the direction") };
            let low = min_usd(&spec, c);
            if !(low <= u && u <= seed * 10.0 && (0.001..=0.5).contains(&s)) { return no(400, &format!("{c}: at least ${low}, stop distance 0.1%~50%")) }
            (usd, stop) = (Some(u), Some(s));
        }
        "close" if pid.and_then(|p| p.strip_prefix("manual_")).is_some_and(|p| plain(p, b"-", 40)) => {}
        _ => return no(400, "unknown request"),
    }
    let (coin, side, pid) = if kind == "open" { (coin, side, None) } else { (None, None, pid) };
    let done = write(&manual_file(cx, "trades.db"), |t| {
        t.execute_batch(MANUAL_SCHEMA)?;
        let new = t.execute("INSERT OR IGNORE INTO manual_orders (id, kind, coin, side, usd, stop_pct, position_id, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)", params![id, kind, coin, side, usd, stop, pid, cx.now()])? == 1;
        t.query_row("SELECT state, reason FROM manual_orders WHERE id = ?", [id], |r| Ok((new, r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
    });
    match done {
        Ok((new, state, reason)) => { cx.memo.forget("board manual"); Resp::json(200, &json!({"ok": true, "new": new, "state": state, "reason": reason})) }
        Err(e) => no(503, &format!("could not write the order request: {e}")),
    }
}

// ── screen memory: price alerts, drawings ──
const ALERTS_MAX: usize = 200;
/// The alert job (at-jobs) changes the same file → locked while reading, changing and writing it.
fn alert_file<T>(cx: &Ctx, edit: impl FnOnce(&mut Vec<Value>) -> Res<T>) -> Res<T> {
    let p = cx.root.join("data/price_alerts.json");
    let lost = |e: std::io::Error| { eprintln!("alert file: {e}"); "could not write the alert file".to_string() };
    let lock = File::options().create(true).append(true).open(p.with_extension("lock")).map_err(lost)?;
    lock.lock().map_err(lost)?;
    let old = alerts(cx)?;
    let mut all = old.clone();
    let r = edit(&mut all)?;
    if all != old { replace(&p, &serde_json::to_string_pretty(&all).unwrap()).map_err(|e| { eprintln!("alert file: {e}"); "could not write the alert file".to_string() })? }
    Ok(r)
}
fn alert(cx: &Ctx, q: &Req) -> Result<Value, (u16, String)> {
    let bad = |s: &str| Err((200, s.to_string()));
    let (coin, ex, dir) = (q.arg("coin").unwrap_or("").to_uppercase(), q.arg("exchange").unwrap_or("").to_lowercase(), q.arg("dir").unwrap_or(""));
    if !["upbit", "binance", "okx"].contains(&&ex[..]) { return bad(&format!("price alerts take upbit, binance and okx symbols only (exchange given: {})", if ex == "equity" { "stocks".into() } else { clean(&ex) })) }
    if !plain(&coin, b"", 15) { return bad("odd symbol name") }      // the alert job puts it into the exchange's address
    let Some(px) = q.arg("price").and_then(|p| p.parse::<f64>().ok()).filter(|p| p.is_finite()) else { return bad("the price is a number") };
    if px <= 0.0 { return bad("the price must be above 0") }
    if !["above", "below"].contains(&dir) { return bad("the direction is above (breaks upwards) or below (breaks downwards)") }
    let full = format!("at most {ALERTS_MAX} alerts — delete unused ones and try again");
    let now = cx.now();
    alert_file(cx, |all| {
        if let Some(a) = all.iter().find(|a| a["coin"] == coin && a["exchange"] == ex && a["dir"] == dir && a["price"].as_f64() == Some(px) && a["triggered"] != true) { return Ok(a.clone()) }
        if all.len() >= ALERTS_MAX { return Err(full.clone()) }
        let first = format!("{}", (now * 1000.0) as i64);
        let id = (0..).map(|k| if k == 0 { first.clone() } else { format!("{first}-{k}") }).find(|i| all.iter().all(|a| a["id"] != *i)).unwrap();
        all.push(json!({"id": id, "coin": coin, "exchange": ex, "price": px, "dir": dir, "note": clean(q.arg("note").unwrap_or("")), "created": now, "triggered": false}));
        Ok(all[all.len() - 1].clone())
    }).map_err(|e| (if e == full { 409 } else { 200 }, e))
}
fn forget_alert(cx: &Ctx, id: &str) -> Res<bool> { alert_file(cx, |all| { let n = all.len(); all.retain(|a| a["id"] != id); Ok(all.len() < n) }) }

const DRAWINGS_MAX: usize = 500;
fn draw(cx: &Ctx, q: &Req, _: &[&str]) -> Resp {
    static ONE: Mutex<()> = Mutex::new(());      // between counting and writing, and for temp files of the same name
    let b = match body(q) { Ok(b) => Value::Object(b), Err(r) => return r };
    let Some(p) = b["ns"].as_str().zip(b["key"].as_str()).and_then(|(n, k)| drawing(cx, n, k)) else { return no(400, "bad ns/key") };
    if !b["drawings"].is_object() { return no(400, "the drawings are not a table") }      // taken as empty it would wipe the saved drawings
    let mut doc = json!({"drawings": b["drawings"]});
    if b["layers"].is_object() { doc["layers"] = b["layers"].clone() }
    let text = doc.to_string();
    if text.len() > 256 * 1024 { return no(413, "drawings too large") }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = p.parent().unwrap();
    let saved = match files(dir, ".json") { Ok(l) => l.len(), Err(e) => return no(500, &e) };
    if !p.exists() && saved >= DRAWINGS_MAX { return no(409, &format!("at most {DRAWINGS_MAX} saved drawings")) }
    match std::fs::create_dir_all(dir).map_err(|e| e.to_string()).and_then(|_| replace(&p, &text)) { Ok(()) => Resp::json(200, &json!({"ok": true})), Err(e) => { eprintln!("saving drawings: {e}"); no(500, "could not save the drawings") } }
}

// ── child programs: report, assistant ──
extern "C" { fn kill(pid: i32, sig: i32) -> i32; }
/// Runs it to the end: (did it succeed, output, error text). Input and output go through temp files — a full pipe would make both sides wait. Past the time limit its children are ended too.
fn child(c: &mut Command, input: &str, limit: Duration) -> Res<(bool, String, String)> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("at-web-child-{}-{}", std::process::id(), N.fetch_add(1, SeqCst)));
    let (at, e) = (|f: &str| dir.join(f), |x: std::io::Error| { eprintln!("child program: {x}"); "could not start the program".to_string() });
    let go = |c: &mut Command| -> Res<(bool, String, String)> {
        std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(at("in"), input)).map_err(e)?;
        c.stdin(File::open(at("in")).map_err(e)?).stdout(File::create(at("out")).map_err(e)?).stderr(File::create(at("err")).map_err(e)?).process_group(0);
        let (mut p, end) = (c.spawn().map_err(e)?, Instant::now() + limit);
        let done = loop {
            if let Some(s) = p.try_wait().map_err(e)? { break s }
            if Instant::now() > end { unsafe { kill(-(p.id() as i32), 9); } if let Err(x) = p.wait() { eprintln!("could not collect the child program: {x}") } return Err(format!("no answer for {} s", limit.as_secs())) }
            std::thread::sleep(Duration::from_millis(20));
        };
        let read = |f: &str| -> Res<String> { Ok(String::from_utf8_lossy(&std::fs::read(at(f)).map_err(|x| { eprintln!("{f} of the child program: {x}"); "could not read the program's output" })?).trim().to_string()) };
        Ok((done.success(), read("out")?, read("err")?))
    };
    let r = go(c);
    let _ = std::fs::remove_dir_all(&dir);      // clearing temp files — the answer is right even if this fails
    r
}

/// Makes the daily report now and sends it to the messenger — the same program as the scheduled job.
fn report(cx: &Ctx, _: &Req, _: &[&str]) -> Resp {
    let run = child(Command::new(&cx.jobs).args(["report", "daily", "--send"]).current_dir(&cx.root), "", cx.child_limit.min(Duration::from_secs(60)));
    let (done, out, err) = match run { Ok(x) => x, Err(e) => return no(200, &format!("could not make the report — {e}")) };
    let cut = |from: &str, to: &str| out.split_once(from).and_then(|x| x.1.split_once(to)).map(|x| x.0.replace(',', ""));
    // the Korean forms: an at-jobs program from before M106.3 still answers with them
    let mut v = json!({"ok": done && out.lines().any(|l| l == "sent" || l == "보냄"), "report_date": cut("daily_", ".md"), "capital": cut("**Capital $", "**").or_else(|| cut("**자본 $", "**")).and_then(|x| x.parse::<f64>().ok()), "trades_today": cut("\nTrades ", " ").or_else(|| cut("\n거래 ", "건")).and_then(|x| x.parse::<i64>().ok())});
    if v["ok"] == false { v["error"] = json!(err.lines().chain(out.lines()).filter(|l| !l.trim().is_empty()).last().unwrap_or("the report program ended without a word")) }
    Resp::json(200, &v)
}

const NOTE: &str = "\n\n## Rules of this screen\n- You are the observation assistant of an automatic trading system. You give no advice to buy or sell. Write labels and sentences in the language of the question.\n- Copy numbers **exactly** as they are in the snapshot below (no rounding, adding up, calculating or guessing). Without a basis, say in a Callout that the snapshot has no basis for it.\n- Tables (Table), bars (BarChart) and lines (LineChart) only from snapshot values. Short: 1 to 3 cards.";
/// Subscription login only — if the program sees a key it prefers the way billed by use.
const KEYS: [&str; 4] = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "GEMINI_API_KEY", "GOOGLE_API_KEY"];
/// One question about the present state → an answer in the screen's language, and the numbers in it that are not in the state.
fn assist(cx: &Ctx, q: &Req, _: &[&str]) -> Resp {
    let b = match body(q) { Ok(b) => Value::Object(b), Err(r) => return r };
    let ask: String = b["question"].as_str().unwrap_or("").trim().chars().take(500).collect();
    let go = || -> Res<(String, Value)> {
        if cx.model.is_empty() { return Err("no LLM connected".into()) }
        if ask.is_empty() { return Err("the question is empty".into()) }
        let rule = std::fs::read_to_string(cx.root.join("dashboard/openui_prompt.txt")).map_err(|_| "could not read the description of the screen language (openui_prompt.txt)")?;
        config(cx)?;      // the error text of the function below contains a path
        let s = brief::snapshot(&cx.root, cx.now(), &|p| if p == "manual" { manual(cx) } else { positions(cx) }).map_err(|e| { eprintln!("assistant: {e}"); "could not read the present state".to_string() })?;
        let mut c = Command::new(&cx.claude);
        c.args(["-p", "--model", &cx.model, "--output-format", "json", "--tools", "", "--no-session-persistence", "--setting-sources", ""]).current_dir(std::env::temp_dir());
        for k in KEYS { c.env_remove(k); }
        let (done, out, err) = child(&mut c, &format!("{rule}{NOTE}\n\nSnapshot:\n{}\nQuestion: {ask}", s.to_string().chars().take(12_000).collect::<String>()), cx.child_limit).map_err(|e| format!("LLM call failed ({e})"))?;
        let v: Value = serde_json::from_str(&out).unwrap_or(Value::Null);
        if !done || v["is_error"] != false || v["subtype"] != "success" { eprintln!("assistant: {out} {err}"); return Err(format!("LLM call failed ({})", v["result"].as_str().unwrap_or("could not read the answer").chars().take(160).collect::<String>())) }
        let text = v["result"].as_str().unwrap_or("").lines().map(|l| l.trim_end().trim_end_matches("```")).filter(|l| !l.starts_with("```")).collect::<Vec<_>>().join("\n").trim().to_string();
        if text.is_empty() { return Err("LLM call failed (empty answer)".into()) }
        Ok((text, s))
    };
    Resp::json(200, &match go() {
        Ok((text, s)) => { let odd = brief::made_up(&text, &s); json!({"lang": text, "ok": odd.is_empty(), "unverified": odd, "error": null, "snapshot_date": s["date"]}) }
        Err(e) => json!({"lang": "", "ok": false, "unverified": [], "error": e, "snapshot_date": null}),
    })
}
