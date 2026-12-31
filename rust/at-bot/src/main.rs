//! at-bot — the executable (M89). There is no path to a real order: paper only.
//!   at-bot replay --spec spec.json --data <data root> --start <s> --end <s> --out trades.jsonl [--state <folder>]
//!     --state = go on from the folder's trades.db and paper_state.db, and write to them
//!     stock strategy = always a new wallet, --out = the wallet file (JSON). The spec must hold pay_dividends
//! Output = the trade rows of the ledger (one JSON per line, ordered by close, entry, engine, symbol) + a last line with what is still open — the shape of tests/golden/m89/*.jsonl.
//!   at-bot run --specs a.spec.json,b.spec.json …   (several engines — the other arguments as below, without --status)
//!   at-bot run --spec spec.json --state <folder> --owner <owner> --store <price store> --md http://marketdata:8090 [--status <file>]   (runs all the time, paper)
//!     --direct true = straight from the exchange (curl) while the market data service is away · --cover 45 = the second program: when a seat of the main one is empty for 45 seconds it only closes positions in its place, and gives the seat back when the main one returns (needs another --owner)
//!   at-bot desk --specs a.spec.json,… --state <folder> --logs <folder> --owner desk --md http://marketdata:8090 --duties tell,account,alive [--config config.yaml]   (alerts, account watch, the line that says we are alive: at_runtime::desk. config = also makes the engine specs, at start and every day at 00:30 UTC)
//!   at-bot spec --config config.yaml --data <data root> --out <folder> [--specs-only true]   (operation: <engine>.spec.json for every engine that is on + first wallets, clearing up engines that are off, pause table, roster. true = only the spec files, to compare with the present ones)
//!   at-bot spec --config config.yaml --data <data root> --strategy <id> --start <s> --end <s> --out spec.json   (replay spec — an array when there are several engines)
use at_engines::{build_live, build_replay, go_live, Daily};
use at_runtime::desk::{self, Desk};
use at_runtime::ledger::Ledger;
use at_runtime::live;
use at_runtime::limits::Limits;
use at_runtime::quotes::Quotes;
use at_runtime::replay::{iso_naive, mask_ids, Driver, UNSAVED};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

fn args() -> Result<(String, HashMap<String, String>), String> {
    let mut it = std::env::args().skip(1);
    let mode = it.next().ok_or("no mode (replay)")?;
    let mut m = HashMap::new();
    while let Some(k) = it.next() {
        let k = k.strip_prefix("--").ok_or_else(|| format!("unknown argument {k}"))?.to_string();
        m.insert(k.clone(), it.next().ok_or_else(|| format!("--{k} has no value"))?);
    }
    Ok((mode, m))
}

fn read_json(p: &str) -> Result<Value, String> { serde_json::from_str(&std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?).map_err(|e| format!("{p}: {e}")) }
fn str_of(v: &Value, k: &str) -> Result<String, String> { v[k].as_str().map(String::from).ok_or_else(|| format!("spec has no {k}")) }

fn replay(a: &HashMap<String, String>) -> Result<(), String> {
    let get = |k: &str| a.get(k).cloned().ok_or_else(|| format!("--{k} is needed"));
    let num = |k: &str| -> Result<f64, String> { get(k)?.parse().map_err(|_| format!("--{k} is epoch seconds")) };
    let specs = match read_json(&get("spec")?)? { Value::Array(v) => v, one => vec![one] };
    if is_equity(&specs[0]) { return replay_equity(a, &specs[0], num("start")?, num("end")?) }
    let (mut engines, mut cx) = build_replay(&specs, &PathBuf::from(get("data")?))?;
    if let Some(d) = a.get("state") {
        cx.ledger = Some((ledger(d)?, str_of(&specs[0], "wallet_key")?));
        for (e, v) in engines.iter_mut().zip(&specs) {
            let mine = cx.restore(&str_of(v, "name")?, &str_of(v, "since")?)?;
            e.resume(cx.ledger()?)?;
            e.restore(&mine)?;
        }
    }
    let delay = specs[0]["close_delay"].as_f64().ok_or("spec has no close_delay")?;
    Driver::new(delay).run(&mut engines, &mut cx, num("start")?, num("end")?)?;
    let mut rows = std::mem::take(&mut cx.trades);
    rows.iter_mut().for_each(mask_ids);
    rows.sort_by_key(|r| ["closed_at", "opened_at", "engine", "symbol"].map(|k| r[k].as_str().unwrap_or("").to_string()));
    let open: Vec<Value> = engines.iter().flat_map(|e| e.open_rows()).collect();
    let mut by: serde_json::Map<String, Value> = Default::default();
    for r in &open { let n = by.entry(r["engine"].as_str().unwrap_or("").to_string()).or_insert(json!(0)); *n = json!(n.as_u64().unwrap_or(0) + 1); }
    let mut open = open;
    open.sort_by_key(|r| ["opened_at", "engine", "symbol"].map(|k| r[k].as_str().unwrap_or("").to_string()));
    let mut out: String = rows.iter().map(|r| format!("{r}\n")).collect();
    let mut last = json!({"open": by, "open_rows": open});
    if !cx.funding_gaps.borrow().is_empty() { last["funding_gaps"] = json!(*cx.funding_gaps.borrow()) }
    let left = at_runtime::data::LEFT_OUT.lock().unwrap_or_else(|e| e.into_inner());
    if !left.is_empty() { last["left_out"] = json!(*left) }
    out.push_str(&format!("{last}\n"));
    std::fs::write(get("out")?, out).map_err(|e| e.to_string())
}

/// Once-a-day engine (US stocks): how to open it, from the registration table.
type OpenDaily = fn(&Value, &Path, Option<PathBuf>, bool) -> Result<Box<dyn Daily>, String>;
fn daily(v: &Value) -> Option<OpenDaily> { v["strategy"].as_str().and_then(at_engines::registry::find).and_then(|s| s.daily) }
fn is_equity(v: &Value) -> bool { daily(v).is_some() }

/// Stock replay: one first day sets the starting point, then to the end. It is one calculation a day, so there is no resuming: always from the beginning.
fn replay_equity(a: &HashMap<String, String>, v: &Value, start: f64, end: f64) -> Result<(), String> {
    let get = |k: &str| a.get(k).cloned().ok_or_else(|| format!("--{k} is needed"));
    if a.contains_key("state") { return Err("a stock replay always starts from the beginning, without --state".into()) }
    if !v["pay_dividends"].is_boolean() { return Err("spec has no pay_dividends — false when measuring with dividend-adjusted prices (already in the values), true when comparing with paper trading".into()) }
    let (out, day) = (PathBuf::from(get("out")?), |s: f64| iso_naive((s * 1e6) as i64)[..10].to_string());
    match std::fs::remove_file(&out) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", out.display())), _ => {} }
    let open = daily(v).ok_or("not a once-a-day (stock) strategy")?;
    let mut e = open(v, &PathBuf::from(get("data")?), Some(out), true)?;
    e.advance(&day(start))?;
    e.advance(&day(end))?;
    e.save()
}

fn ledger(dir: &str) -> Result<Ledger, String> { let d = PathBuf::from(dir); Ledger::open(&d.join("trades.db"), &d.join("paper_state.db")) }

/// Runs all the time (live.rs). --specs a,b,… = one thread per engine (when one dies only that engine starts again, 1 second later, from its spec), status file = <engine>.status.json next to the spec. --spec = just one.
/// One engine: a virtual clock with --sim-start and --sim-end (prices = past data under --data, for tests), else live (paper) with --store and --md.
fn run(a: &HashMap<String, String>) -> Result<(), String> {
    live::catch_signals();
    let shared: OnceLock<Arc<Mutex<Limits>>> = OnceLock::new();
    let Some(list) = a.get("specs") else { return run_one(a, &shared, &Default::default()) };
    std::thread::scope(|sc| {
        for spec in list.split(',').filter(|x| !x.is_empty()) {
            let (mut a, shared) = (a.clone(), &shared);
            a.insert("status".into(), spec.replace(".spec.json", ".status.json"));
            a.insert("spec".into(), spec.into());
            sc.spawn(move || {
                let (mut last, back) = (String::new(), Arc::new(AtomicU64::new(0)));
                while !live::STOP.load(Ordering::SeqCst) {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_one(&a, shared, &back))).unwrap_or_else(|_| Err("panic".into()));
                    if r.as_ref().is_err_and(|e| e == NO_COVER) { return }
                    let Err(e) = r else { if a.contains_key("cover") { continue } return };      // a stop signal is a normal end · the second program has given the seat back, so it waits again
                    let wait = if e.contains(UNSAVED) || e.contains(live::HANDOVER) { 90 } else { 1 };   // do not keep retrying a ledger that cannot be saved to. Meanwhile the second program covers (status "save failed" → within seconds)
                    if e != last { eprintln!("error: {spec}: {e} — restarting this engine only"); last = e }
                    for _ in 0..wait { if !live::STOP.load(Ordering::SeqCst) { std::thread::sleep(std::time::Duration::from_secs(1)) } }
                }
            });
        }
    });
    Ok(())
}

/// A stock strategy decides once a day, so there is no stop to cover — the second program skips its spec.
const NO_COVER: &str = "engine with nothing to cover";

/// Everyone shares the limits of the engine that started first.
fn share(mine: &mut Arc<Mutex<Limits>>, all: &OnceLock<Arc<Mutex<Limits>>>) { *mine = all.get_or_init(|| mine.clone()).clone() }

/// A stock engine: when the data service has all daily bars it writes "up to this day" (<engine>.ready.json); the engine goes on to that day and saves its wallet file. It runs once a day and takes the seat (lease) only then — so two processes never do the same day twice.
fn run_equity(a: &HashMap<String, String>, text: &str, v: &Value) -> Result<(), String> {
    let get = |k: &str| a.get(k).cloned().ok_or_else(|| format!("--{k} is needed"));
    let open = daily(v).ok_or("not a once-a-day (stock) strategy")?;
    let (spec, dir, owner, name) = (PathBuf::from(get("spec")?), PathBuf::from(get("state")?), get("owner")?, str_of(v, "name")?);
    let (ready, status) = (PathBuf::from(spec.to_string_lossy().replace(".spec.json", ".ready.json")), a.get("status").map(PathBuf::from));
    let (mine, l) = (v["runtime"] == "rust", ledger(&get("state")?)?);
    // only the time of the last decision is taken from the old status file — missing or broken means unknown (the next decision writes it anew)
    let mut judged = a.get("status").and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| v["judged_at"].as_f64());
    let (mut fault, mut said, mut retry, mut late) = (None::<String>, 0.0, 0.0, (String::new(), 10.0));      // late = (the day waited for, the next pause in seconds)
    let mut blind = None::<String>;      // why the signal file cannot be read at present — clears itself once it can
    let (mut done, mut brief, mut signal) = (String::new(), Value::Null, String::new());      // an empty brief = the wallet has not been read yet
    while !live::STOP.load(Ordering::SeqCst) {
        if std::fs::read_to_string(&spec).map_err(|e| format!("spec {}: {e}", spec.display()))? != text { return Err("spec changed — starting again".into()) }
        let now = at_runtime::ledger::now_s();
        if brief.is_null() && now - said >= 10.0 {      // a wallet that cannot be read must not stand as "running, $0" until the next close. Clears itself once it is mended
            match open(v, &dir, None, false) {
                Ok(e) => (done, fault, brief) = (e.last_done().unwrap_or("").to_string(), None, e.brief()),
                Err(e) => { if fault.as_ref() != Some(&e) { eprintln!("error: {name}: {e}") } fault = Some(e) }
            }
        }
        let (sig, until) = match ready_until(&ready) { Ok(x) => { blind = None; x } Err(e) => { if blind.as_ref() != Some(&e) { eprintln!("error: {name}: {e}") } blind = Some(e); (signal.clone(), String::new()) } };
        if sig != signal { (signal, retry, late.1) = (sig.clone(), 0.0, 10.0) }      // new daily bars are in — drop the longer pause and go at once (the sender waits only 90 seconds)
        let got = if mine && until > done && now >= retry { l.lease_acquire(&name, &owner, now, 600.0) } else { Ok(false) };          // a generous expiry: the work here takes less than a second
        if let Err(e) = &got { fault = Some(format!("could not take the seat: {e}")); retry = now + 10.0; said = 0.0 }
        if got == Ok(true) {
            let r = open(v, &dir, None, false).and_then(|mut e| { let n = e.advance(&until)?; Ok((e, n)) });
            if let Err(e) = l.lease_release(&name, &owner) { eprintln!("{name}: releasing the seat failed (it will expire): {e}") }
            match r {
                Ok((e, n)) => {
                    for m in e.notes() { if let Err(x) = desk::alert(&dir, now, "error", m) { eprintln!("error: {x}") } }
                    let (end, b) = (e.last_done().unwrap_or("").to_string(), e.brief());      // after giving up the seat — holding it while the daily bars are read again would make the one taking over miss the day
                    if n > 0 { judged = Some(now); eprintln!("{name}: {n} days forward → {end}, total {}", b["value"]) }
                    if end < until {                                                  // this can last over a night or a weekend → one log line a day, the pause grows from 10 seconds to 5 minutes
                        if late.0 != until { eprintln!("{name}: no daily bar up to {until} (record ends {end}) — looking again"); late = (until.clone(), 10.0) }
                        retry = now + late.1;
                        late.1 = f64::min(late.1 * 2.0, 300.0);
                    }
                    (done, fault, brief) = (end, None, b);
                }
                Err(e) => { if fault.as_ref() != Some(&e) { eprintln!("error: {name}: {e}") } fault = Some(e); retry = now + 10.0 }
            }
            said = 0.0;
        }
        if let Some(p) = status.as_ref().filter(|_| now - said >= 10.0) {
            said = now;
            let s = json!({"engine": name, "owner": owner, "state": if mine { "running" } else { "resting" }, "now": now, "fault": fault.as_ref().or(blind.as_ref()), "entry_block": at_engines::drained(v).then_some(live::CLOSED), "engine_capital": brief["value"], "open": brief["holdings"].as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default(),
                           "margin": null, "end": done, "until": until, "equity": true,
                           "why": if mine { brief["why"].clone() } else { Value::Null }, "judged_at": if mine { judged } else { None }});      // a resting engine does not send out an old decision under a new time
            let tmp = p.with_extension("tmp");
            if let Err(e) = std::fs::write(&tmp, format!("{s}\n")).and_then(|_| std::fs::rename(&tmp, p)) { eprintln!("state file: {e}") }
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Ok(())
}

/// The "up to this day" that was written (raw text, day). No file = no signal yet (empty text); unreadable or without a day = an error — taking it for "nothing to do" would skip the day.
fn ready_until(p: &Path) -> Result<(String, String), String> {
    let sig = match std::fs::read_to_string(p) { Ok(s) => s, Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()), Err(e) => return Err(format!("{}: {e}", p.display())) };
    let v: Value = serde_json::from_str(&sig).map_err(|e| format!("{}: {e}", p.display()))?;
    let until = v["until"].as_str().filter(|d| at_engines::spec::days(d).is_ok()).ok_or_else(|| format!("{}: until is not a date ({})", p.display(), v["until"]))?.to_string();
    Ok((sig, until))
}

/// One engine until it ends. shared = the account limits the engines of one process share.
fn run_one(a: &HashMap<String, String>, shared: &OnceLock<Arc<Mutex<Limits>>>, back: &Arc<AtomicU64>) -> Result<(), String> {
    let get = |k: &str| a.get(k).cloned().ok_or_else(|| format!("--{k} is needed"));
    let num = |k: &str, d: f64| -> Result<f64, String> { a.get(k).map_or(Ok(d), |x| x.parse().map_err(|_| format!("--{k} is a number"))) };
    let text = std::fs::read_to_string(get("spec")?).map_err(|e| format!("spec {}: {e}", a["spec"]))?;
    let spec: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if is_equity(&spec) {
        if a.contains_key("cover") { return Err(NO_COVER.into()) }
        return run_equity(a, &text, &spec);
    }
    let str = |k: &str| spec[k].as_str().map(String::from).ok_or_else(|| format!("spec has no {k}"));
    let (dir, sim) = (get("state")?, a.contains_key("sim-start"));
    let own = spec["state_dir"].as_str();                                    // manual paper orders: their own ledger and wallet files (kept apart from the strategies' capital, limits and results)
    let dir = own.map_or(dir.clone(), |d| PathBuf::from(&dir).join(d).to_string_lossy().into_owned());
    let db = PathBuf::from(&dir).join("trades.db");
    let (mut eng, mut cx) = if sim {
        let (mut es, mut c) = build_replay(std::slice::from_ref(&spec), &PathBuf::from(get("data")?))?;
        go_live(&spec, &mut c, &db, None, None)?;
        (es.remove(0), c)
    } else { build_live(&spec, &PathBuf::from(get("store")?), &get("md")?, &db)? };
    if let Some(l) = cx.live.as_mut().filter(|_| a.get("direct").is_some_and(|x| x == "true")) { l.quotes = l.quotes.take().map(|q| q.with_direct(at_runtime::direct::curl)) }
    if let (Some(l), None) = (&mut cx.live, own) { share(&mut l.limits, shared) }
    cx.ledger = Some((ledger(&dir)?, str("wallet_key")?));
    let start = num("sim-start", 0.0)?;
    let cfg = live::Cfg { owner: get("owner")?, close_delay: spec["close_delay"].as_f64().ok_or("spec has no close_delay")?, tick_s: num("tick", 5.0)?, hb_s: num("hb", 10.0)?,
                          ttl_s: num("ttl", 30.0)?, poll_s: num("poll", 0.1)?, mine: spec["runtime"].as_str().is_none_or(|r| r == "rust"), px_fail_s: if own.is_some() { f64::INFINITY } else { num("px-fail", 60.0)? }, hold: spec["hold"].as_str().map(String::from), window: (spec["window"][0].as_f64(), spec["window"][1].as_f64()), spec: Some((PathBuf::from(get("spec")?), text)), fire_on_start: !sim, status: a.get("status").map(PathBuf::from),
                          end: if sim { Some(num("sim-end", 0.0)?) } else { None },
                          cover: if a.contains_key("cover") { Some(live::Cover { after_s: num("cover", 45.0)?, back: back.clone() }) } else { None } };
    let (name, since) = (str("name")?, str("since")?);
    live::run(eng.as_mut(), &mut cx, if sim { live::Time::Sim(start) } else { live::Time::Wall }, &cfg, &live::STOP, |e, c| {
        let mine = c.restore(&name, &since)?;
        eprintln!("{name}: lease taken, {} restored", mine.len());
        e.resume(c.ledger()?)?;
        e.restore(&mine)
    })
}

/// When to make the engine specs next: after a success the next 00:30 UTC (new listings, changed order rules; keeps clear of the full hour, when bars close), else in 10 minutes.
fn next_spec(now: f64, ok: bool) -> f64 { if ok { ((now - 1800.0) / 86400.0).floor() * 86400.0 + 86400.0 + 1800.0 } else { now + 600.0 } }

/// Makes the specs again at start and every day — the same content leaves the file alone, so the engine does not restart. The same error is told only once.
fn keep_specs(config: String, state: String) {
    let a: HashMap<String, String> = [("out", format!("{state}/rust")), ("data", state.clone()), ("config", config)].map(|(k, v)| (k.to_string(), v)).into();
    let (mut at, mut last) = (0.0, String::new());
    while !live::STOP.load(Ordering::SeqCst) {
        let now = at_runtime::ledger::now_s();
        if now >= at {
            let r = std::panic::catch_unwind(|| at_engines::boot::command(&a)).unwrap_or_else(|_| Err("panic".into()));
            at = next_spec(now, r.is_ok());
            let e = r.err().unwrap_or_default();
            if !e.is_empty() { eprintln!("error: engine specs: {e}") }
            if e.is_empty() || e == last { last = e } else { match desk::alert(&PathBuf::from(&state), now, "error", &format!("not every engine spec could be made (going on with the previous ones, trying again every 10 minutes): {e}")) { Ok(()) => last = e, Err(x) => eprintln!("error: {x}") } }      // an alert that could not be left is tried again next time
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// The spec of an engine just added is only now being written by keep_specs — without this wait the first read leaves an error and the deploy counts it as a failure (seen on 12-27). If it still is not there in time, go on and let the error be told.
fn wait_files(l: &[PathBuf], s: f64) {
    let t = std::time::Instant::now();
    while !live::STOP.load(Ordering::SeqCst) && t.elapsed().as_secs_f64() < s && l.iter().any(|p| !p.exists()) { std::thread::sleep(std::time::Duration::from_millis(100)) }
}

/// The desk (at_runtime::desk): the work around trading.
fn desk(a: &HashMap<String, String>) -> Result<(), String> {
    let get = |k: &str| a.get(k).cloned().ok_or_else(|| format!("--{k} is needed"));
    let list = |k: &str| -> Result<Vec<String>, String> { Ok(get(k)?.split(',').filter(|x| !x.is_empty()).map(String::from).collect()) };
    live::catch_signals();
    if let Some(c) = a.get("config").cloned() { let s = get("state")?; std::thread::spawn(move || keep_specs(c, s)); }
    let q = Quotes::new(&get("md")?);
    let specs: Vec<PathBuf> = list("specs")?.into_iter().map(PathBuf::from).collect();
    if a.contains_key("config") { wait_files(&specs, 60.0) }
    let mut d = Desk::new(desk::Cfg { specs, state: get("state")?.into(), logs: get("logs")?.into(), owner: get("owner")?, duties: list("duties")? }, Box::new(move || q.fx()))?;
    while !live::STOP.load(Ordering::SeqCst) {
        d.step(at_runtime::ledger::now_s());
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    Ok(())
}

fn main() {
    let r = args().and_then(|(mode, a)| match mode.as_str() { "replay" => replay(&a), "run" => run(&a), "desk" => desk(&a), "spec" => at_engines::boot::command(&a), m => Err(format!("unknown mode {m}")) });
    if let Err(e) = r { eprintln!("error: {e}"); std::process::exit(1) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use at_runtime::risk::L0;

    #[test]
    fn engines_share_the_first_limits() {
        let mk = || Arc::new(Mutex::new(Limits::new("x".into(), L0 { max_orders_per_minute: 1, max_notional_per_coin_usd: 1.0 })));
        let (all, mut a, mut b) = (OnceLock::new(), mk(), mk());
        share(&mut a, &all);
        share(&mut b, &all);
        assert!(Arc::ptr_eq(&a, &b));
    }

    #[test]
    fn specs_are_remade_at_half_past_midnight_utc() {
        let day = 20_000.0 * 86400.0;
        for (now, want) in [(0.0, 1800.0), (1799.0, 1800.0), (1800.0, 88200.0), (50_000.0, 88200.0)] { assert_eq!(next_spec(day + now, true), day + want, "{now}") }
        assert_eq!(next_spec(day, false), day + 600.0);
    }

    #[test]
    fn the_desk_waits_for_the_spec_of_a_new_engine() {
        let p = std::env::temp_dir().join(format!("at_bot_spec_{}", std::process::id()));
        let q = p.clone();
        let w = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(300)); std::fs::write(q, "{}").unwrap() });
        wait_files(&[p.clone()], 30.0);
        assert!(p.exists());
        w.join().unwrap();
        std::fs::remove_file(&p).unwrap();
        let t = std::time::Instant::now();
        wait_files(&[p], 0.3);
        assert!((0.3..5.0).contains(&t.elapsed().as_secs_f64()), "goes on after waiting when it never appears");
    }

    #[test]
    fn a_signal_that_cannot_be_read_is_not_a_quiet_day() {
        let d = std::env::temp_dir().join(format!("at_bot_ready_{}", std::process::id()));
        std::fs::create_dir_all(d.join("dir")).unwrap();
        let p = d.join("x.ready.json");
        assert_eq!(ready_until(&p), Ok(Default::default()), "no signal yet");
        for bad in ["", "{\"until\": \"2026-12", "{}", r#"{"until": null}"#, r#"{"until": "tomorrow"}"#] {
            std::fs::write(&p, bad).unwrap();
            assert!(ready_until(&p).is_err(), "{bad}");
        }
        assert!(ready_until(&d.join("dir")).is_err(), "it is there but cannot be read");
        let good = r#"{"until": "2026-12-24"}"#;
        std::fs::write(&p, good).unwrap();
        assert_eq!(ready_until(&p), Ok((good.into(), "2026-12-24".into())));
        std::fs::remove_dir_all(d).unwrap();
    }
}
