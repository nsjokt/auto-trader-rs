//! The desk (at-bot desk, M102.1 ②) — the work around trading: alerts (tell), account watch, interest and equity record (account), the line that says we are alive (alive).
//! Only the one holding the ledger seat duty:<name> does it — so that two desks running while one is replaced do not send the same alert or book the same interest twice.
//! Apart from the seat, the ledger holds only values that may be cut off at any time: drawdown state (dd_guard), last trade (desk_trades), block alerts (desk_blocks), state already told (desk_tell).
use crate::ledger::{Db, Ledger, Res};
use crate::replay::iso_naive;
use rusqlite::{params, OptionalExtension, Params, Row, Transaction};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

pub mod account;
pub mod tell;

pub const TTL_S: f64 = 30.0;            // without renewal for this long the seat is free
const BEAT_S: f64 = 10.0;
const REST_S: f64 = 15.0;               // a duty that failed rests this long before the next try. No other program takes over — the error shows in desk.status.json and in an alert

/// Tables the old Python bot used to make (same shape as core/events, risk_state, engine_control and risk_manager). Created only in an empty ledger.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (id INTEGER PRIMARY KEY AUTOINCREMENT, timestamp TEXT NOT NULL, event_type TEXT NOT NULL, engine TEXT, coin TEXT, severity TEXT DEFAULT 'info', message TEXT, data TEXT);
CREATE INDEX IF NOT EXISTS idx_events_timestamp ON events(timestamp DESC);
CREATE INDEX IF NOT EXISTS idx_events_type ON events(event_type);
CREATE INDEX IF NOT EXISTS idx_events_engine ON events(engine);
CREATE TABLE IF NOT EXISTS risk_state (id INTEGER PRIMARY KEY, trading_state TEXT NOT NULL DEFAULT 'ACTIVE', reason TEXT, updated_at TEXT NOT NULL, updated_by TEXT);
CREATE TABLE IF NOT EXISTS engine_control (engine_name TEXT PRIMARY KEY, strategy_type TEXT, exchange TEXT, coin TEXT, interval TEXT, active INTEGER NOT NULL DEFAULT 1,
  effective_active INTEGER DEFAULT 1, regime_at TEXT, paused_at TEXT, paused_reason TEXT, circuit_breaker_count INTEGER NOT NULL DEFAULT 0, last_event_at TEXT, updated_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS equity_snapshots (at TEXT NOT NULL, engine TEXT NOT NULL, capital REAL, unrealized REAL, equity REAL, reason TEXT, PRIMARY KEY (at, engine));";

pub(crate) fn iso(t: f64) -> String { iso_naive((t * 1e6).round() as i64) }

/// The spec of one engine, with its status file and "told until" file next to it.
pub struct Spec { pub name: String, pub v: Value, path: PathBuf }
impl Spec {
    fn read(path: &Path) -> Res<Spec> {
        let e = |x: String| format!("spec {}: {x}", path.display());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path).map_err(|x| e(x.to_string()))?).map_err(|x| e(x.to_string()))?;
        Ok(Spec { name: v["name"].as_str().ok_or_else(|| e("no name".into()))?.into(), v, path: path.into() })
    }
    fn beside(&self, ext: &str) -> PathBuf { PathBuf::from(self.path.to_string_lossy().replace(".spec.json", ext)) }
    /// A coin engine that belongs to the strategy account — not stocks (their own wallet file) and not manual orders (state_dir, their own ledger).
    pub fn coin(&self) -> bool { self.v["seed_usd"].is_number() && !self.own() }
    pub fn own(&self) -> bool { self.v["state_dir"].is_string() }
    pub fn rust(&self) -> bool { self.v["runtime"] == "rust" }
    fn text(&self, k: &str) -> Res<&str> { self.v[k].as_str().ok_or_else(|| format!("{}: spec has no {k}", self.name)) }
    fn num(&self, k: &str) -> Res<f64> { self.v[k].as_f64().ok_or_else(|| format!("{}: spec has no {k}", self.name)) }
    /// The status the engine wrote. Missing, broken or older than age seconds = None — every caller treats that as "state unknown".
    pub fn status(&self, now: f64, age: f64) -> Option<Value> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(self.beside(".status.json")).ok()?).ok()?;
        (now - v["now"].as_f64()? < age).then_some(v)
    }
}

pub struct Cfg { pub specs: Vec<PathBuf>, pub state: PathBuf, pub logs: PathBuf, pub owner: String, pub duties: Vec<String> }
struct Duty { name: String, held: bool, beat: f64, rest: f64, error: Option<String> }
/// What a duty needs for one run.
pub struct Cx<'a> { pub l: &'a Ledger, pub specs: &'a [Spec], pub state: &'a Path, pub now: f64 }

pub struct Desk { cfg: Cfg, l: Ledger, specs: Vec<Spec>, read_at: f64, duties: Vec<Duty>, tell: tell::Tell, account: account::Account, fx: Box<dyn Fn() -> Res<f64>>, said: f64 }

impl Desk {
    /// fx = KRW per USD (to convert won in the wallet check).
    pub fn new(cfg: Cfg, fx: Box<dyn Fn() -> Res<f64>>) -> Res<Desk> {
        if let Some(x) = cfg.duties.iter().find(|d| !["tell", "account", "alive"].contains(&d.as_str())) { return Err(format!("--duties unknown {x}")) }
        if cfg.duties.is_empty() || cfg.specs.is_empty() { return Err("--duties or --specs is empty".into()) }
        let l = Ledger::open(&cfg.state.join("trades.db"), &cfg.state.join("paper_state.db"))?;
        l.write(Db::Trades, Box::new(|t| {
            t.execute_batch(SCHEMA)?;
            t.execute("INSERT OR IGNORE INTO risk_state (id, trading_state, reason, updated_at, updated_by) VALUES (1, 'ACTIVE', 'init', ?, 'bot_internal')", [iso(crate::ledger::now_s())])
        }))?;
        let duties = cfg.duties.iter().map(|d| Duty { name: d.clone(), held: false, beat: f64::NEG_INFINITY, rest: f64::NEG_INFINITY, error: None }).collect();
        Ok(Desk { cfg, l, specs: vec![], read_at: f64::NEG_INFINITY, duties, tell: Default::default(), account: Default::default(), fx, said: f64::NEG_INFINITY })
    }

    /// Every second. Each duty keeps its own intervals.
    pub fn step(&mut self, now: f64) {
        if now - self.read_at >= 60.0 {
            let (good, bad): (Vec<_>, Vec<_>) = self.cfg.specs.iter().map(|p| Spec::read(p)).partition(|r| r.is_ok());
            for e in bad.into_iter().filter_map(Result::err) { eprintln!("error: {e}") }
            if good.len() == self.cfg.specs.len() || self.specs.is_empty() { self.specs = good.into_iter().filter_map(Result::ok).collect() }      // if one cannot be read, keep the previous ones — do not go on without just that engine
            if self.specs.len() == self.cfg.specs.len() { self.read_at = now }
        }
        for d in &mut self.duties {
            if now < d.rest { continue }
            let r = (|| {
                if self.specs.len() != self.cfg.specs.len() { return Err("some specs could not be read".to_string()) }
                if now - d.beat >= BEAT_S { d.held = self.l.lease_acquire(&format!("duty:{}", d.name), &self.cfg.owner, now, TTL_S)?; d.beat = now }
                if !d.held { return Ok(()) }
                let cx = Cx { l: &self.l, specs: &self.specs, state: &self.cfg.state, now };
                match d.name.as_str() { "tell" => self.tell.step(&cx), "account" => self.account.step(&cx, &*self.fx), _ => self.tell.alive(&cx, &self.cfg.logs) }
            })();
            if let Err(e) = &r {
                eprintln!("error: {} — {e} · again in {REST_S:.0} s", d.name);
                if d.error.as_ref() != Some(e) { say(&self.cfg.state, now, "error", &format!("rustdesk: {} failed — {e}. Trying until it works (this duty is stopped meanwhile)", d.name)) }
                (d.held, d.beat, d.rest) = (false, f64::NEG_INFINITY, now + REST_S);
            }
            d.error = r.err();
        }
        if now - self.said >= BEAT_S {
            self.said = now;
            let v = json!({"now": now, "owner": self.cfg.owner, "held": self.duties.iter().filter(|d| d.held).map(|d| &d.name).collect::<Vec<_>>(),
                           "errors": self.duties.iter().filter_map(|d| d.error.as_ref().map(|e| (d.name.clone(), Value::from(e.as_str())))).collect::<serde_json::Map<_, _>>()});
            if let Err(e) = put(&self.cfg.state.join("desk.status.json"), &v) { eprintln!("error: {e}") }
        }
    }
}

/// Replaces a file as a whole (so that a reader never sees half of it).
pub(crate) fn put(p: &Path, v: &Value) -> Res<()> {
    let tmp = p.with_extension("desk.tmp");
    std::fs::write(&tmp, format!("{v}\n")).and_then(|_| std::fs::rename(&tmp, p)).map_err(|e| format!("{}: {e}", p.display()))
}

const OUTBOX_MAX: usize = 200;          // core/alerts.OUTBOX_MAX. Urgent ones are never held back — a full stop or a tripped breaker happens once and has no second chance to be told
static SEQ: AtomicU32 = AtomicU32::new(0);
/// One alert = one file in the outbox (same shape as core/alerts._outbox_put). The job alertflush sends them every minute.
pub fn alert(state: &Path, now: f64, level: &str, text: &str) -> Res<()> {
    let d = state.join("alert_outbox");
    let e = |x: std::io::Error| format!("alert box {}: {x}", d.display());
    std::fs::create_dir_all(&d).map_err(e)?;
    if level != "emergency" && std::fs::read_dir(&d).map_err(e)?.flatten().filter(|f| f.path().extension().is_some_and(|x| x == "json")).count() >= OUTBOX_MAX { return Err(format!("the alert box is full — could not leave: {text}")) }
    let name = d.join(format!("{:013}_desk{}_{:06}", (now * 1000.0) as i64, std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));      // every container runs as process 1, so the name holds "desk"
    let tmp = name.with_extension("tmp");
    std::fs::write(&tmp, json!({"t": now, "level": level, "text": text, "source": "auto_trader"}).to_string()).and_then(|_| std::fs::rename(&tmp, name.with_extension("json"))).map_err(e)
}
/// An alert about something that already happened: failing to leave it does not undo the thing.
pub(crate) fn say(state: &Path, now: f64, level: &str, text: &str) { if let Err(e) = alert(state, now, level, text) { eprintln!("error: {e}") } }

/// One event row (core/events.record).
#[allow(clippy::too_many_arguments)]
pub(crate) fn event(t: &Transaction, now: f64, kind: &str, engine: Option<&str>, coin: Option<&str>, severity: &str, message: &str, data: &Value) -> rusqlite::Result<usize> {
    t.execute("INSERT INTO events (timestamp, event_type, engine, coin, severity, message, data) VALUES (?, ?, ?, ?, ?, ?, ?)", params![iso(now), kind, engine, coin, severity, message, (!data.is_null()).then(|| data.to_string())])
}

impl Ledger {
    pub(crate) fn rows<T, P: Params>(&self, sql: &str, p: P, f: impl FnMut(&Row) -> rusqlite::Result<T>) -> Res<Vec<T>> {
        let e = |x: rusqlite::Error| format!("ledger read: {x}");
        let mut q = self.read.prepare_cached(sql).map_err(e)?;
        let v = q.query_map(p, f).map_err(e)?.collect::<rusqlite::Result<Vec<T>>>().map_err(e);
        v
    }
    pub(crate) fn one<P: Params>(&self, sql: &str, p: P) -> Res<f64> { self.read.query_row(sql, p, |r| r.get(0)).map_err(|x| format!("ledger read: {x}")) }
    /// State of the account (state, reason, set by).
    pub(crate) fn trading_state(&self) -> Res<(String, String, String)> {
        self.read.query_row("SELECT trading_state, COALESCE(reason, '?'), COALESCE(updated_by, '?') FROM risk_state WHERE id = 1", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional().map_err(|x| format!("ledger read: {x}")).map(|r| r.unwrap_or(("ACTIVE".into(), "default".into(), "?".into())))
    }
}
