//! Alerts (D10, D13, D17, D23) and the alive line (D28, D29) — moved here from Told, Follower and Seat._report of the Python core/rust_seat and the state alerts and heartbeat of the coordinator.
use super::{alert, event, put, Cx, Spec};
use crate::ledger::{Db, Res};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::Path;

const STEP_S: f64 = 5.0;                // rust_seat.STEP_S
const READY_S: f64 = 30.0;              // rust_seat.READY_S
const GONE_S: f64 = 75.0;               // the second program takes an empty seat after 45 seconds (--cover) — only a seat still empty after that is told here
const HEARTBEAT_S: f64 = 3600.0;        // config heartbeat.interval_min 60
const ALIVE_S: f64 = 60.0;
const LINE_EVERY: u64 = 5;            // one alive line every 5 minutes — the parity check takes a gap of more than 15 minutes as a time without trading
const LOG_MAX: u64 = 6 << 20;           
const BLIND: [&str; 2] = ["waiting for quotes", "save failed"];
const WATCHING: [&str; 2] = ["running", "covering"];
const COVERED: &str = "Python only covers the watch over exits";
const SLOT: &str = "desk_tell";

/// st = what has been told {issues: {engine: {reason, since}}, gone: {engine: when}, open: {engine: is something held}, state: account state, beat: when the last heartbeat was sent}. Kept in the ledger too, so that a restart does not say the same again.
#[derive(Default)]
pub struct Tell { at: f64, st: Option<Value>, started: bool, alive_at: f64, lines: u64 }

impl Tell {
    pub fn step(&mut self, cx: &Cx) -> Res<()> {
        if cx.now - self.at < STEP_S { return Ok(()) }
        self.at = cx.now;
        let old = match self.st.take() { Some(s) => s, None => cx.l.strategy_state(SLOT)?.filter(Value::is_object).unwrap_or_else(|| json!({"issues": {}, "gone": {}, "open": {}})) };
        let mut st = old.clone();
        let r = self.all(cx, &mut st);
        let saved = if st != old { cx.l.save_strategy_state(SLOT, &st, &super::iso(cx.now)) } else { Ok(()) };
        self.st = Some(st);      // what was said is remembered even if saving fails
        r.and(saved)
    }

    fn all(&mut self, cx: &Cx, st: &mut Value) -> Res<()> {
        let names: Vec<&str> = cx.specs.iter().filter(|s| s.coin()).map(|s| s.name.as_str()).collect();
        if !self.started {
            let (msg, data, now) = (format!("Bot started with {} engines", names.len()), json!({"engines": names}), cx.now);
            cx.l.write(Db::Trades, Box::new(move |t| event(t, now, "bot_start", None, None, "info", &msg, &data)))?;
            self.started = true;
        }
        let mut r = Ok(());
        for s in cx.specs.iter().filter(|s| s.coin() || s.own()) {
            r = r.and(told(cx, s));                                    // a broken alert field of one engine does not keep back what the others say
            let (was, now_is) = (st["issues"][&s.name]["reason"].as_str().map(String::from), if s.own() { Some(alone(cx, s, st)) } else { seat(cx, s, st)? });
            let Some(is) = now_is else { continue };
            if is == was { continue }
            match &is {
                Some(x) if x == COVERED => {}                          // the old Python bot told it itself when it covered (a seat with a runtime other than rust)
                Some(x) => alert(cx.state, cx.now, if s.own() { "error" } else { "warning" }, &format!("{}: {x}", s.name))?,
                None if s.own() => {}
                None => alert(cx.state, cx.now, "warning", &format!("{}: back to normal", s.name))?,
            }
            match is { Some(x) => st["issues"][&s.name] = json!({"reason": x, "since": cx.now.round()}), None => { st["issues"].as_object_mut().map(|o| o.remove(&s.name)); } }
        }
        let (state, reason, by) = cx.l.trading_state()?;
        if st["state"] != state.as_str() {
            if let (Some(last), true) = (st["state"].as_str(), by != "dd_guard") {      // the drawdown guard tells its own changes
                alert(cx.state, cx.now, "warning", &format!("🛡️ Trading state: {last} → **{state}** (by {by})\nreason: {reason}"))?;
            }
            st["state"] = state.into();
        }
        if cx.now - st["beat"].as_f64().unwrap_or(0.0) >= HEARTBEAT_S {
            alert(cx.state, cx.now, "info", &format!("💓 heartbeat desk — engines={}", names.len()))?;
            st["beat"] = cx.now.into();
        }
        r
    }

    /// The alive line and the list of troubled engines. Shape of the line = heartbeat of core/market_clock (the parity check in at-jobs reads the times of this log).
    pub fn alive(&mut self, cx: &Cx, logs: &Path) -> Res<()> {
        if cx.now - self.alive_at < ALIVE_S { return Ok(()) }
        self.alive_at = cx.now;
        let on: Vec<&Spec> = cx.specs.iter().filter(|s| s.coin() && s.rust()).collect();
        if !on.is_empty() && on.iter().all(|s| s.status(cx.now, ALIVE_S).is_some()) {
            self.lines += 1;
            if self.lines % LINE_EVERY == 1 { line(logs, cx.now, "INFO", &format!("core.market_clock: ChartClock heartbeat: {} ticks (total), {} engines this tick (exits/continuous entries)", self.lines, on.len()))? }
        }
        let bad = cx.l.strategy_state(SLOT)?.map(|v| v["issues"].clone()).unwrap_or_else(|| json!({}));
        put(&cx.state.join("exec_timing.json"), &json!({"updated": cx.now, "bar": {}, "tick": {}, "prewarm": {}, "passes": [], "degraded": bad, "mem": mem()}))
    }
}

/// Tells each alert (notes) of the status file once. The time told until (.told) is a file, so whoever takes over does not say the same again.
fn told(cx: &Cx, s: &Spec) -> Res<()> {
    let p = s.beside(".told");
    let save = |t: f64| { let tmp = p.with_extension("told.desk"); std::fs::write(&tmp, format!("{t:?}")).and_then(|_| std::fs::rename(&tmp, &p)).map_err(|e| format!("{}: {e}", p.display())) };
    let last = match std::fs::read_to_string(&p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return save(cx.now),                        // an engine seen for the first time = from now on
        Err(e) => return Err(format!("{}: {e}", p.display())),
        Ok(x) => x.trim().parse::<f64>().ok().filter(|t| t.is_finite()).unwrap_or(f64::NEG_INFINITY),      // broken = all alerts left (up to 10) once more — better than losing them
    };
    let notes: Vec<(f64, String)> = match s.status(cx.now, f64::INFINITY).map(|v| v["notes"].clone()) {
        None | Some(Value::Null) => vec![],
        Some(v) => serde_json::from_value(v).map_err(|e| format!("odd shape in the alerts of {}: {e}", s.name))?,
    };
    let mut new: Vec<_> = notes.into_iter().filter(|n| n.0 > last).collect();
    new.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (t, msg) in &new {
        if let Err(e) = alert(cx.state, cx.now, "error", &format!("{}: {msg}", s.name)) {
            if let Some(x) = new.iter().rev().find(|n| n.0 < *t) { save(x.0)? }      // what was already said is saved before leaving (of two with the same time, both again — better than losing one)
            return Err(e)
        }
    }
    new.last().map_or(Ok(()), |n| save(n.0))
}

/// Trouble of a coin engine (outer None = not known yet, leave it as it is).
fn seat(cx: &Cx, s: &Spec, st: &mut Value) -> Res<Option<Option<String>>> {
    if !s.rust() { return Ok(st["issues"].as_object_mut().and_then(|o| o.remove(&s.name)).and(None)) }      // an engine switched off in the config, resting (holds nothing — retire in boot.rs)
    let (row, status) = (cx.l.lease_row(&s.name)?.filter(|r| cx.now - r.2 < super::TTL_S), s.status(cx.now, READY_S));
    if let Some((_, runtime, _)) = &row {
        st["gone"].as_object_mut().map(|o| o.remove(&s.name));
        return Ok(Some(match &status {
            _ if runtime != "rust" => Some(COVERED.into()),
            Some(v) => v["fault"].as_str().map(|f| format!("Rust engine stopped new entries: {f}")),
            None => Some("the Rust engine's status file stopped changing".into()),
        }));
    }
    let gone = st["gone"][&s.name].as_f64().unwrap_or(cx.now);
    st["gone"][&s.name] = gone.into();
    Ok((cx.now - gone >= GONE_S).then(|| Some("the Rust engine is stopped — and no program covers for it. Check rustbot and rustguard".into())))
}

/// Manual paper orders: they have their own ledger, so only the status file is looked at (rust_seat.Follower).
fn alone(cx: &Cx, s: &Spec, st: &mut Value) -> Option<String> {
    let v = s.status(cx.now, f64::INFINITY).unwrap_or_default();      // missing or broken counts as stopped
    let (state, fresh) = (v["state"].as_str().unwrap_or("running"), cx.now - v["now"].as_f64().unwrap_or(0.0) < 60.0);
    if let (true, Some(o)) = (WATCHING.contains(&state), v["open"].as_array()) { st["open"][&s.name] = (!o.is_empty()).into() }      // an empty list while starting or after a failed save does not mean "holds nothing"
    if st["open"][&s.name] == true && (!fresh || BLIND.contains(&state)) {
        return Some(format!("the Rust engine {} while it holds something (money in transit counts). Check rustbot and rustguard", if fresh { format!("cannot watch ({state})") } else { "is stopped".into() }));
    }
    v["fault"].as_str().map(|f| format!("Rust engine error — {f}"))
}

/// One line of logs/bot.log (in the shape of Python logging, UTC).
fn line(logs: &Path, now: f64, level: &str, text: &str) -> Res<()> {
    let p = logs.join("bot.log");
    let e = |x: std::io::Error| format!("{}: {x}", p.display());
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > LOG_MAX) {
        for i in (1..5).rev() { let _ = std::fs::rename(logs.join(format!("bot.log.{i}")), logs.join(format!("bot.log.{}", i + 1))); }      // numbers that do not exist are skipped
        std::fs::rename(&p, logs.join("bot.log.1")).map_err(e)?;
    }
    let ms = (now * 1000.0) as i64;
    let at = format!("{},{:03}", &at_core::fill::py_naive_str(ms * 1000)[..19], ms % 1000);
    std::fs::OpenOptions::new().create(true).append(true).open(&p).and_then(|mut f| f.write_all(format!("{at} [{level}] {text}\n").as_bytes())).map_err(e)
}

/// Free memory (core/market_clock.mem_status). Nothing when not on Linux.
fn mem() -> Value {
    let t = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kb = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)?.trim_start_matches(':').split_whitespace().next()?.parse::<i64>().ok());
    match (kb("MemTotal"), kb("MemAvailable")) { (Some(a), Some(b)) => Value::Object(Map::from_iter([("total_mb".into(), (a / 1024).into()), ("available_mb".into(), (b / 1024).into())])), _ => Value::Null }
}
