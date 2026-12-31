//! The day of the stock strategies (trading day = calendar of the market named in the spec): once the daily bars and dividends of every needed symbol are in, write "up to this day" (<engine>.ready.json); after the engine has moved on, copy its fills to the ledger and leave a heartbeat line. The old Python bot did this.
//! Decisions, fills and saving the wallet belong to rustbot. Here the wallet is only read.
use crate::{calendar as cal, collect::files_day, store::put, venue::{Place, Stocks}};
use at_runtime::data::Res;
use rusqlite::{params, Connection, OpenFlags};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

const HOUR: i64 = 3_600_000;
/// Ample time for rustbot to see the signal and move on (s)
const WAIT_S: f64 = 90.0;

/// state = folder of the engine states (rust/, trades.db, wallets), logs = folder for the heartbeat lines. told = per engine (day, which trouble) — each trouble is told once a day.
pub struct Days { pub state: PathBuf, pub logs: Option<PathBuf>, told: BTreeMap<String, Vec<(String, &'static str)>>, beat: BTreeMap<String, (String, i64)> }

fn read(p: &Path) -> Res<Value> { std::fs::read(p).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string())).map_err(|e| format!("{}: {e}", p.display())) }
/// The symbols whose daily bars a stock engine waits for.
pub fn needs(v: &Value) -> Vec<&str> { v["symbols"].as_array().into_iter().flatten().chain([&v["equity_symbol"], &v["bond_symbol"]]).filter_map(Value::as_str).collect() }
/// The market a spec trades in, by its `market`.
fn market(v: &Value) -> Res<&'static dyn Stocks> { Place::ALL.iter().filter(|p| v["market"] == p.id().venue).find_map(|p| p.stocks()).ok_or_else(|| format!("the calendar of market {} is not in the market list (at-data venue.rs)", v["market"])) }
fn text<'a>(v: &'a Value, k: &str) -> Res<&'a str> { v[k].as_str().ok_or_else(|| format!("spec has no {k}")) }

impl Days {
    pub fn new(state: PathBuf, logs: Option<PathBuf>) -> Self { Days { state, logs, told: BTreeMap::new(), beat: BTreeMap::new() } }

    /// Returns what is new to alert.
    pub fn step(&mut self, now: i64) -> Vec<String> {
        let dir = self.state.join("rust");
        let mut specs = match std::fs::read_dir(&dir).and_then(|d| d.map(|x| x.map(|x| x.path())).collect::<Result<Vec<_>, _>>()) {
            Ok(v) => v.into_iter().filter(|p| p.to_string_lossy().ends_with(".spec.json")).map(Ok).collect(),
            Err(e) => vec![Err(format!("{}: {e}", dir.display()))],
        };
        specs.sort();
        // a file whose market cannot be told counts its days with the first market of the list
        let any = Place::ALL.iter().find_map(|p| p.stocks()).map_or(now.div_euclid(cal::DAY_MS), |s| s.calendar().last_done(now));
        let mut out = vec![];
        for p in specs {
            let name = p.as_ref().map_or("spec folder".into(), |p| p.file_name().unwrap_or_default().to_string_lossy().replace(".spec.json", ""));
            let mut day = cal::iso(any);
            let bad = match p.and_then(|p| read(&p)) {
                Ok(v) if v["market"].is_null() || v["runtime"] != "rust" => None,
                Ok(v) => market(&v).and_then(|m| { day = cal::iso(m.calendar().last_done(now)); self.one(&name, &v, m, &day, now) }).unwrap_or_else(|e| Some(("error", e))),
                Err(e) => Some(("spec", e)),
            };
            let Some((what, why)) = bad else { continue };
            let told = self.told.entry(name.clone()).or_default();
            told.retain(|x| x.0 == day);
            if told.iter().any(|x| x.1 == what) { continue }
            told.push((day.clone(), what));
            out.push(format!("[stocks] {name}: {day} cannot go on — {why}"));
        }
        out
    }

    fn at(&self, v: &Value, k: &str) -> Res<PathBuf> { Ok(self.state.join(text(v, k)?.strip_prefix("data/").ok_or_else(|| format!("{k} must be under data/"))?)) }

    fn one(&mut self, name: &str, v: &Value, m: &dyn Stocks, day: &str, now: i64) -> Res<Option<(&'static str, String)>> {
        let w = read(&self.at(v, "state_path")?)?;
        let end = w["equity_curve"].as_array().ok_or("the wallet has no equity_curve")?.last().and_then(|x| x[0].as_str()).unwrap_or("").to_string();
        if end.as_str() >= day {
            let seen = (end, now.div_euclid(cal::DAY_MS));
            if self.beat.get(name) == Some(&seen) { return Ok(None) }
            self.fills(text(v, "account")?, m.currency(), &w)?;
            self.line(v, &w, now)?;
            self.beat.insert(name.into(), seen);
            return Ok(None)
        }
        let (dir, last_done) = (self.at(v, "data_dir")?, |t| m.calendar().last_done(t));
        let want = last_done(now);
        let mut need = needs(v);
        if need.is_empty() { return Err("the spec has no symbols".into()) }
        need.retain(|s| files_day(&dir.join(format!("{s}_1d.parquet"))) < want);
        if !need.is_empty() { return Ok((last_done(now - HOUR) == want).then(|| ("daily bars", format!("daily bars are late: {} — once they come it goes on by itself. If this goes on, look at the market data registry ({}:<symbol>.{} 1d) and the log of the market data service", need.join(", "), m.id().venue, m.id().market)))) }
        let ready = self.state.join(format!("rust/{name}.ready.json"));
        let (old, s) = (read(&ready).unwrap_or_default(), now as f64 / 1000.0);      // missing or broken = no signal given yet → written anew just below
        if old["until"] != day {
            put(&ready, json!({"until": day, "at": s}).to_string().as_bytes())?;
            println!("{name}: daily bars ready up to {day}");
            return Ok(None)
        }
        let waited = s - old["at"].as_f64().unwrap_or(0.0);
        if waited < WAIT_S { return Ok(None) }
        let st = read(&self.state.join(format!("rust/{name}.status.json"))).unwrap_or_default();      // missing or broken = told as 'stopped' below
        Ok(if let Some(f) = st["fault"].as_str() { Some(("engine", f.to_string())) }
           else if s - st["now"].as_f64().unwrap_or(0.0) > WAIT_S { Some(("stopped", "rustbot is not running".into())) }
           else { (waited > 3600.0).then(|| ("progress", "all daily bars are there, but no progress for more than an hour".into())) })
    }

    /// Copies the wallet's fills to the ledger table fills (same rows as the old Python bot wrote). Rows already there stay — they are what stops a start with a new wallet when the wallet file is gone (at-engines/boot.rs).
    fn fills(&self, account: &str, currency: &str, w: &Value) -> Res<()> {
        let trades = w["trades"].as_array().ok_or("the wallet has no trades")?;
        if trades.is_empty() { return Ok(()) }
        let p = self.state.join("trades.db");
        let e = |x: rusqlite::Error| format!("{}: {x}", p.display());
        let mut c = Connection::open_with_flags(&p, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(e)?;      // do not create a missing ledger — it means a wrong folder was given
        c.busy_timeout(Duration::from_secs(5)).map_err(e)?;
        let t = c.transaction().map_err(e)?;
        t.execute_batch("CREATE TABLE IF NOT EXISTS fills (account TEXT NOT NULL, seq INTEGER NOT NULL, filled_on TEXT NOT NULL, instrument_id TEXT NOT NULL, asset_class TEXT NOT NULL, venue TEXT NOT NULL, currency TEXT NOT NULL,
                         symbol TEXT NOT NULL, side TEXT NOT NULL, quantity REAL NOT NULL, price REAL NOT NULL, notional REAL NOT NULL, cost REAL NOT NULL, PRIMARY KEY (account, seq))").map_err(e)?;
        for (i, x) in trades.iter().enumerate() {
            let (Some(day), Some(sym), Some(side), Some(px), Some((usd, cost))) = (x["date"].as_str(), x["ticker"].as_str(), x["side"].as_str(), x["price"].as_f64().filter(|p| *p > 0.0), x["delta_usd"].as_f64().zip(x["cost_usd"].as_f64())) else { return Err(format!("odd shape of trade {i} of the wallet: {x}")) };
            t.execute("INSERT OR IGNORE INTO fills VALUES (?, ?, ?, ?, 'equity', ?, ?, ?, ?, ?, ?, ?, ?)",
                      params![account, i as i64, day, format!("{}:{sym}.EQ", account.to_uppercase()), account, currency, sym, side, usd.abs() / px, px, usd.abs(), cost]).map_err(e)?;
        }
        t.commit().map_err(e)
    }

    /// One line a day. Nothing alerts when this line stops — late daily stock bars are watched by the freshness table on the screen.
    fn line(&self, v: &Value, w: &Value, now: i64) -> Res<()> {
        let (Some(d), Some(f)) = (&self.logs, v["heartbeat_path"].as_str()) else { return Ok(()) };      // set up without heartbeat lines
        let p = d.join(f.strip_prefix("logs/").ok_or("heartbeat_path must be under logs/")?);
        let last = &w["equity_curve"].as_array().and_then(|a| a.last()).cloned().unwrap_or_default();
        let held: Vec<String> = w["shares"].as_object().into_iter().flatten().filter(|x| x.1.as_f64().is_some_and(|q| q > 0.0)).map(|x| format!("'{}'", x.0)).collect();
        std::fs::OpenOptions::new().create(true).append(true).open(&p)
            .and_then(|mut o| o.write_all(format!("{}+00:00 end={} value={} holdings=[{}]\n", at_runtime::replay::iso_naive(now / 1000 * 1_000_000), last[0].as_str().unwrap_or(""), last[1], held.join(", ")).as_bytes()))
            .map_err(|e| format!("{}: {e}", p.display()))
    }
}
