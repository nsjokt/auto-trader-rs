//! Reads the ledger and state files, nothing else. It neither creates nor changes a table.
use crate::ctx::{each, files, json_file, name, Ctx};
use at_runtime::data::Res;
use rusqlite::{types::ValueRef, Connection, OpenFlags, Params};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The day the wallets were split — before it the paper records mix the money of several strategies, so they do not count as results.
pub const SINCE: &str = "2026-11-21T00:00:00";
/// Leaves out rows that are not trades (interest, its reference point, money adjustments).
pub const REAL: &str = "trade_type NOT IN ('floor', 'floor_anchor', 'adjustment')";
/// LLM judgement ledgers the Mac runs itself (outside the trade ledger) and the names the screen gives them.
pub const JUDGES: [(&str, &str); 4] = [("live_judge", "LLM live decisions (observation)"), ("live_judge_us", "LLM live decisions — US stocks (observation)"), ("live_judge_pos", "LLM live decisions — with position data (observation)"), ("live_judge_sns", "LLM live decisions — with Bluesky posts (observation)")];

/// The ledgers of the instruction files (strategies/*.llm.md) that have a record here, after the four. A file taken out keeps its record.
pub fn judges(cx: &Ctx) -> Vec<(String, String)> {
    let mut l: Vec<String> = std::fs::read_dir(cx.root.join("data")).into_iter().flatten().flatten().filter(|d| d.path().join("judgments.jsonl").exists()).map(|d| d.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(FILES)).collect();      // no data folder = no such ledger; what else is missing then is told elsewhere
    l.sort();
    JUDGES.iter().map(|(e, n)| (e.to_string(), n.to_string())).chain(l.into_iter().map(|e| { let n = format!("LLM live decisions — {} (observation)", &e[FILES.len()..]); (e, n) })).collect()
}
pub const FILES: &str = at_jobs::ledger::words::DIR;
/// Does this ledger still judge? An instruction file does while the config names it; an unreadable config counts as yes.
pub fn judge_on(cx: &Ctx, e: &str) -> bool { e.strip_prefix(FILES).is_none_or(|n| crate::ctx::config(cx).map_or(true, |c| c["llm_ledgers"].as_array().is_some_and(|l| l.iter().any(|x| x == n)))) }

pub fn db_error(e: rusqlite::Error) -> String { eprintln!("ledger read: {e}"); "could not read the ledger".into() }      // the raw text holds a path

/// None when there is no file. wait = seconds to wait while it is being written.
pub fn open(p: &Path, wait: f64) -> Res<Option<Connection>> {
    if !p.exists() { return Ok(None) }
    let c = Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(db_error)?;
    c.busy_timeout(Duration::from_secs_f64(wait)).map_err(db_error)?;
    Ok(Some(c))
}
pub fn main_db(cx: &Ctx) -> Res<Connection> { open(&cx.root.join("data/trades.db"), 5.0)?.ok_or("no ledger file".into()) }

/// A table is made when the writing program first writes to it → no table means 'no record yet', a failed question is an error.
pub fn has(c: &Connection, table: &str) -> Res<bool> { c.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?", [table], |r| r.get::<_, i64>(0)).map(|n| n > 0).map_err(db_error) }

/// {column name: value} per row.
pub fn rows(c: &Connection, sql: &str, args: impl Params) -> Res<Vec<Map<String, Value>>> {
    let mut st = c.prepare(sql).map_err(db_error)?;
    let cols: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
    let got = st.query_map(args, |r| cols.iter().enumerate().map(|(i, k)| Ok((k.clone(), match r.get_ref(i)? {
        ValueRef::Integer(n) => json!(n), ValueRef::Real(x) => json!(x), ValueRef::Text(t) => json!(String::from_utf8_lossy(t)), _ => Value::Null,
    }))).collect()).map_err(db_error)?;
    got.collect::<Result<_, _>>().map_err(db_error)
}
/// First cell of the first row.
pub fn one(c: &Connection, sql: &str, args: impl Params) -> Res<Value> { Ok(rows(c, sql, args)?.into_iter().next().and_then(|r| r.into_iter().next()).map_or(Value::Null, |x| x.1)) }
pub fn arr(v: Vec<Map<String, Value>>) -> Value { v.into_iter().map(Value::Object).collect() }

/// metadata and engine_state of the ledger: JSON or Python notation ({'a': None}). A cell never written is empty; one that is written but cannot be read says so — it shows in the reason field of the trade.
pub fn meta(raw: &Value) -> Value {
    let s = raw.as_str().unwrap_or("");
    if s.trim().is_empty() { return json!({}) }
    let v = serde_json::from_str(s).ok().or_else(|| { let mut p = Lit { s: s.as_bytes(), i: 0 }; let v = p.value(0)?; p.gap(); (p.i == s.len()).then_some(v) });
    v.filter(Value::is_object).unwrap_or(json!({"reason": "could not read the record", "error": "could not read the record"}))
}

struct Lit<'a> { s: &'a [u8], i: usize }
impl Lit<'_> {
    fn gap(&mut self) { while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) { self.i += 1 } }
    fn eat(&mut self, c: u8) -> bool { self.gap(); let ok = self.s.get(self.i) == Some(&c); self.i += ok as usize; ok }
    fn value(&mut self, depth: usize) -> Option<Value> {
        if depth > 32 { return None }
        self.gap();
        match *self.s.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut m = Map::new();
                while !self.eat(b'}') {
                    let k = match self.value(depth + 1)? { Value::String(k) => k, Value::Number(n) => n.to_string(), _ => return None };
                    if !self.eat(b':') { return None }
                    m.insert(k, self.value(depth + 1)?);
                    if !self.eat(b',') { if self.eat(b'}') { break } return None }
                }
                Some(Value::Object(m))
            }
            c @ (b'[' | b'(') => {
                self.i += 1;
                let (end, mut a) = (if c == b'[' { b']' } else { b')' }, vec![]);
                while !self.eat(end) {
                    a.push(self.value(depth + 1)?);
                    if !self.eat(b',') { if self.eat(end) { break } return None }
                }
                Some(Value::Array(a))
            }
            q @ (b'\'' | b'"') => { self.i += 1; self.text(q) }
            _ => {
                let from = self.i;
                while self.s.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || b"+-.".contains(c)) { self.i += 1 }
                match std::str::from_utf8(&self.s[from..self.i]).ok()? {
                    "None" => Some(Value::Null), "True" => Some(json!(true)), "False" => Some(json!(false)),
                    n if n.contains(|c: char| c.is_ascii_digit()) => n.parse::<i64>().map(|x| json!(x)).or(n.parse::<f64>().map(|x| json!(x))).ok(),
                    _ => None,      // datetime(...), nan and so on
                }
            }
        }
    }
    fn text(&mut self, q: u8) -> Option<Value> {
        let mut out = vec![];
        loop {
            let c = *self.s.get(self.i)?;
            self.i += 1;
            if c == q { return String::from_utf8(out).ok().map(Value::String) }
            if c != b'\\' { out.push(c); continue }
            let e = *self.s.get(self.i)?;
            self.i += 1;
            let hex = match e { b'n' => { out.push(b'\n'); continue } b'r' => { out.push(b'\r'); continue } b't' => { out.push(b'\t'); continue } b'x' => 2, b'u' => 4, b'U' => 8, b'\\' | b'\'' | b'"' => { out.push(e); continue } _ => return None };
            let n = u32::from_str_radix(std::str::from_utf8(self.s.get(self.i..self.i + hex)?).ok()?, 16).ok()?;
            self.i += hex;
            out.extend(char::from_u32(n)?.to_string().as_bytes());
        }
    }
}

pub fn side(m: &Value, first: &str, then: &str) -> &'static str {
    let s = m[first].as_str().or(m[then].as_str()).unwrap_or("").to_lowercase();
    if s.contains("long") || s.contains("buy") { "long" } else if s.contains("short") || s.contains("sell") { "short" } else { "?" }
}
/// The first value that is neither empty nor 0.
pub fn first<'a>(m: &'a Value, keys: &[&str]) -> &'a Value { keys.iter().map(|k| &m[k]).find(|v| !v.is_null() && *v != "" && v.as_f64() != Some(0.0)).unwrap_or(&Value::Null) }
/// A time of the ledger (UTC, sometimes with decimals) → 2026-12-26T01:02:03Z
pub fn at_z(v: &Value) -> Value { v.as_str().filter(|s| !s.is_empty()).map_or(Value::Null, |s| json!(format!("{}Z", s.get(..19).unwrap_or(s).replacen(' ', "T", 1)))) }

/// Realized coin trades since the wallets were split, by time of closing.
pub fn trades(c: &Connection) -> Res<Vec<Map<String, Value>>> { rows(c, &format!("SELECT engine, symbol, opened_at, closed_at, size_usd, pnl_usd, metadata FROM trades WHERE closed_at >= ? AND {REAL} ORDER BY closed_at"), [SINCE]) }

/// Orders that are not finished and whose result is unknown. Only rows of a living engine are believed (those of a stopped one are an old picture).
pub fn unknown_orders(c: &Connection, alive: impl Fn(&str) -> bool) -> Res<Vec<Value>> {
    if !has(c, "orders")? { return Ok(vec![]) }
    Ok(rows(c, "SELECT engine, symbol, side, purpose, state, sent_at FROM orders WHERE state IN ('unknown', 'partial')", [])?.into_iter().filter(|r| r["engine"].as_str().is_some_and(&alive)).map(Value::Object).collect())
}

/// One row of the roster. aux = a stock engine (its book is outside the ledger, state = the state file).
pub struct Seat { pub engine: String, pub strategy: String, pub label: String, pub aux: bool, pub ok: bool, pub state: Option<PathBuf>, pub legs: Value }
pub fn roster(cx: &Ctx, c: &Connection) -> Res<Vec<Seat>> {
    if !has(c, "deploy_roster")? { return Ok(vec![]) }
    let s = |r: &Map<String, Value>, k: &str| r[k].as_str().unwrap_or("").to_string();
    Ok(rows(c, "SELECT engine_name, strategy, aux, status, state_path, group_label, legs FROM deploy_roster", [])?.iter().map(|r| {
        let (engine, aux, mut group) = (s(r, "engine_name"), r["aux"] == 1, s(r, "group_label"));
        if group.is_empty() { group = s(r, "strategy") }
        let label = if aux { group } else { label(&engine, &group) };
        // Holdings of an engine whose legs cannot be read are counted apart as 'unknown' in the exposure table
        Seat { label, aux, strategy: s(r, "strategy"), ok: r["status"] == "ok", legs: serde_json::from_str(&s(r, "legs")).unwrap_or(Value::Null), state: r["state_path"].as_str().filter(|p| !p.is_empty()).map(|p| cx.root.join(p)), engine }
    }).collect())
}
/// Name starts of retired engines whose rows stay in the ledger (no registration any more).
const RETIRED: [&str; 1] = ["stable_kimp_upbit_usdt_"];
/// A retired engine — its rows are hedge rows (the engine detail's `hedge` flag).
pub fn retired(engine: &str) -> bool { RETIRED.iter().any(|p| engine.starts_with(p)) }
/// Engine name → the name on the screen. After the group's name comes what is left of the engine name without strategy and exchange.
pub fn label(engine: &str, group: &str) -> String {
    let tail = at_engines::registry::strategies().iter().map(|s| s.prefix).filter(|p| !p.is_empty()).chain(RETIRED).find_map(|p| engine.strip_prefix(p)).unwrap_or(engine);
    let tail = tail.replace('_', " ").to_uppercase();
    match tail.as_str() { "MULTI 1D" | "EVENT 1D" | "US" | "1D" | "" => group.into(), t => match t.strip_suffix(" NORMAL") { Some(t) => format!("{group} {t} (normal)"), None => format!("{group} {t}") } }
}
/// An engine not on the list keeps its name.
pub fn label_of(seats: &[Seat], engine: &str) -> String { seats.iter().find(|s| s.engine == engine).map_or(engine.into(), |s| s.label.clone()) }

/// A state unchanged for over a minute is stale — so that old values do not look like present ones. An unknown time of writing is stale too.
pub fn aged(cx: &Ctx, mut d: Value) -> Value {
    let age = d["now"].as_f64().map(|t| cx.now() - t);
    d["age_s"] = json!(age.map(|a| (a * 10.0).round() / 10.0));
    d["stale"] = json!(age.is_none_or(|a| a > 60.0));
    d
}
/// The state per engine that the trading program writes. A file that cannot be read stays as that engine's row (stopped + the reason) — left out, it would look like 'no problem'.
pub fn status(cx: &Ctx) -> Res<BTreeMap<String, Value>> {
    Ok(files(&cx.root.join("data/rust"), ".status.json")?.iter().filter_map(|p| {
        let broken = |e: String| json!({"engine": name(p).trim_end_matches(".status.json"), "fault": e});
        let d = match json_file(p) { Ok(None) => return None, Ok(Some(d)) if d["engine"].as_str().is_some_and(|e| !e.is_empty()) => d, Ok(_) => broken("the status file has no engine name".into()), Err(e) => broken(e) };      // None = deleted while the list was read
        Some((d["engine"].as_str().unwrap_or("").to_string(), aged(cx, d)))
    }).collect())
}
/// Positions from the ledger + the stop and target their engine watches, where the record itself has none.
pub fn exits(cx: &Ctx, l: &mut [Value]) {
    if l.is_empty() { return }
    let seen = status(cx);
    for p in l {
        let Some(st) = crate::ctx::told(p, "exits_error", seen.clone()) else { continue };
        let x = p["engine"].as_str().and_then(|e| st.get(e)).map(|d| d["exits"][p["position_id"].as_str().unwrap_or("")].clone()).unwrap_or_default();
        for (k, from) in [("sl_price", "stop"), ("tp_price", "tp")] { if p[k].is_null() { p[k] = x[from].clone() } }
    }
}
pub fn live(d: &Value) -> bool { d["stale"] == false && d["state"] == "running" }
/// Did this LLM ledger ever run in this copy? No = its folder holds nothing but the rules that come with the repository (anchors.txt) and its job left no log. What cannot be read counts as yes: a ledger that ran and stopped keeps its warning.
pub fn judge_ran(cx: &Ctx, e: &str) -> bool {
    let nothing = match std::fs::read_dir(cx.root.join("data").join(e)) { Ok(mut d) => d.all(|f| f.is_ok_and(|f| f.file_name() == "anchors.txt")), Err(x) => x.kind() == std::io::ErrorKind::NotFound };
    !nothing || !matches!(cx.root.join(format!("logs/scheduler_{}.log", e.replace('_', ""))).try_exists(), Ok(false))
}
/// Has a coin engine traded in this copy? Interest rows are written without a trade.
pub fn traded(cx: &Ctx) -> Res<bool> {
    Ok(one(&main_db(cx)?, "SELECT EXISTS (SELECT 1 FROM trades WHERE trade_type NOT IN ('floor', 'floor_anchor')) + EXISTS (SELECT 1 FROM open_positions)", [])?.as_i64().ok_or("could not read the ledger")? > 0)
}
/// (engine → spec, names of specs that could not be read)
pub fn specs(cx: &Ctx) -> (BTreeMap<String, Value>, Vec<String>) {
    let (mut ok, mut lost) = (BTreeMap::new(), vec![]);
    let l = files(&cx.root.join("data/rust"), ".spec.json").unwrap_or_else(|e| { lost.push(e); vec![] });
    for p in l {
        match json_file(&p).ok().flatten().and_then(|d| Some((d["name"].as_str().filter(|n| !n.is_empty())?.to_string(), d))) { Some((_, d)) if d["runtime"].as_str().is_some_and(|r| r != "rust") => {}      // a resting engine (switched off in the config, at-engines boot.rs retire) — not one of the running engines
            Some((n, d)) => { ok.insert(n, d); } None => lost.push(name(&p).trim_end_matches(".spec.json").to_string()) }
    }
    (ok, lost)
}
/// Coin capital = starting capital + every profit and loss in the ledger. The starting capital is in the specs of the coin engines (those without account).
pub fn capital(cx: &Ctx, c: &Connection) -> Res<f64> {
    let (all, lost) = specs(cx);
    let start = all.values().filter(|s| s["account"].is_null()).find_map(|s| s["initial_capital"].as_f64()).ok_or_else(|| if lost.is_empty() { "no engine specs".into() } else { format!("could not read engine specs: {}", lost.join(", ")) })?;
    Ok(start + one(c, "SELECT COALESCE(SUM(pnl_usd), 0.0) FROM trades", [])?.as_f64().ok_or("the P&L sum of the ledger is not a number")?)
}

/// Stock state file. Not there yet (before a trade) = empty; there but unreadable, or lacking a field the engine always writes = an error — never 'nothing held'.
pub fn stock_state(p: Option<&PathBuf>) -> Res<Value> {
    let Some(s) = p.map(|p| json_file(p)).transpose().map_err(|_| "could not read the stock status file")?.flatten() else { return Ok(json!({})) };
    let all = |k: &str, f: fn(&Value) -> bool| s[k].as_array().is_some_and(|l| l.iter().all(f));
    let whole = s["initial_capital"].is_number() && s["shares"].as_object().is_some_and(|m| m.values().all(Value::is_number)) && all("equity_curve", |p| p[0].is_string() && p[1].is_number()) && all("trades", |t| t["ticker"].is_string() && t["price"].is_number() && t["delta_usd"].is_number());
    if whole { Ok(s) } else { Err("the stock status file lacks a field".into()) }
}
const OLD_CLOSE_S: f64 = 7.0 * 86_400.0;      // even across the longest holiday a new close comes within a week
/// Last daily close of a stock. The name comes from the state file — its characters are filtered so that it cannot become a path.
pub fn last_close(cx: &Ctx, sym: &str) -> Res<f64> {
    if !sym.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b)) { return Err("odd symbol name".into()) }
    let p = cx.root.join(format!("data/ohlcv/{sym}_1d.parquet"));
    if !p.exists() { return Err("no close".into()) }
    let (day, (_, px)) = at_runtime::data::read_open_close(&p).map_err(|e| { eprintln!("{sym} close: {e}"); "could not read the close" })?.0.pop().ok_or("no close")?;
    if day < cx.ago(OLD_CLOSE_S)[..10].to_string() { return Err(format!("the close stopped at {day}")) }
    if px > 0.0 && px.is_finite() { Ok(px) } else { Err(format!("odd close ({px})")) }
}
/// Position number → price now of the symbol really traded (from the order row — spot and perpetual differ). When the symbol is known but no price comes, the reason; without an order row it is left out.
pub fn prices(cx: &Ctx, c: &Connection, pids: &[Value]) -> Res<HashMap<String, Res<f64>>> {
    if !has(c, "orders")? { return Ok(HashMap::new()) }
    let mut inst = vec![];
    for p in pids.iter().filter_map(Value::as_str) { if let Some(i) = one(c, "SELECT instrument_id FROM orders WHERE position_id = ? AND purpose = 'open' ORDER BY rowid DESC LIMIT 1", [p])?.as_str() { inst.push((p.to_string(), i.to_string())) } }
    Ok(each(&inst, |(p, i)| (p.clone(), cx.price(i))).into_iter().collect())
}
/// Summary of the last settlement (reports/settlement/<date>.json). null when there is none yet.
pub fn settlement(cx: &Ctx) -> Res<Value> {
    let Some(p) = files(&cx.root.join("reports/settlement"), ".json")?.pop() else { return Ok(Value::Null) };
    json_file(&p)?.filter(|v| v["engines"].is_array()).ok_or_else(|| format!("settlement {} has no engine list", name(&p)))
}
/// One judgement ledger: (judgements, events, state).
pub fn book(cx: &Ctx, e: &str) -> Res<(Vec<Value>, Vec<Value>, Value)> {
    let dir = cx.root.join("data").join(e);
    let st = dir.join("state.json");
    let state = json_file(&st)?.unwrap_or(Value::Null);
    if !state.is_null() && !state["positions"].is_object() { return Err("state.json has no table of holdings".into()) }
    Ok((lines(&dir.join("judgments.jsonl"))?, lines(&dir.join("events.jsonl"))?, state))
}

/// A file with one JSON per line. One broken last line (being written) is dropped, a broken one in the middle is an error.
pub fn lines(p: &Path) -> Res<Vec<Value>> {
    let t = match std::fs::read_to_string(p) { Ok(t) => t, Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]), Err(_) => return Err(format!("could not read {}", name(p))) };      // the reason is cut down to the file name (so that no ledger text mixes in)
    let l: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut out = Vec::with_capacity(l.len());
    for (i, x) in l.iter().enumerate() {
        match serde_json::from_str(x) { Ok(v) => out.push(v), Err(_) if i + 1 == l.len() && !t.ends_with('\n') => {} Err(_) => return Err(format!("{}: line {} is broken", name(p), i + 1)) }      // a last line without a newline = being written right now
    }
    Ok(out)
}
