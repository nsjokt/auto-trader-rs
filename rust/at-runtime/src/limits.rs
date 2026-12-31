//! Limits shared by the account — orders per minute, amount per coin and the account stop, shared by the engines of one program (design §6). Question = one line of JSON, answer = JSON.
//!   reserve{engine, coin, notional[, now]} → {ok, lease} | {ok:false, code}   commit·release{lease[, now]} → {ok}
//! Open positions and the stop state are not remembered but read from the ledger at every reservation → the sums stay right after a restart or a missed commit.
//! In memory there are only reservations not yet in the ledger (5 seconds, or the ttl asked for) and the order times of the last 60 seconds. If the ledger cannot be read, it blocks.
use crate::ledger::now_s;
use crate::replay::iso_naive;
use crate::risk::{check_l0, coin_of, L0};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;

pub const TTL_S: f64 = 5.0;
/// The strategy_state slot in which the old Python bot wrote its state held in memory (drawdown guard) — core/limits_client.STATE_SLOT.
const STATE_SLOT: &str = "account_trading_state";

struct Lease { id: u64, coin: String, notional: f64, until: f64 }

pub struct Limits { db: PathBuf, lim: L0, recent: Option<Vec<f64>>, leases: Vec<Lease>, next: u64 }

fn no(code: &str) -> Value { json!({"ok": false, "code": code}) }

impl Limits {
    pub fn new(db: PathBuf, lim: L0) -> Self { Limits { db, lim, recent: None, leases: vec![], next: 1 } }

    fn read(&self) -> rusqlite::Result<Connection> {
        let c = Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_WRITE)?;      // reading a WAL file needs the right to write; a missing file is not created
        c.busy_timeout(Duration::from_millis(1000))?;
        Ok(c)
    }

    /// The stricter of the state set from screen or messenger (risk_state) and the one the old bot left in its slot. ACTIVE when there is no table yet.
    fn state(c: &Connection) -> rusqlite::Result<&'static str> {
        let has = |t: &str| c.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?", [t], |r| r.get::<_, i64>(0)).map(|n| n > 0);
        let mut all = vec![];
        if has("risk_state")? { all.extend(c.query_row("SELECT trading_state FROM risk_state WHERE id = 1", [], |r| r.get::<_, String>(0)).optional()?) }
        if has("strategy_state")? { all.extend(c.query_row("SELECT data FROM strategy_state WHERE slot = ?", [STATE_SLOT], |r| r.get::<_, String>(0)).optional()?) }
        let any = |s: &str| all.iter().any(|x| x.trim_matches('"') == s);
        if let Some(x) = all.iter().find(|x| !["HALTED", "REDUCING", "ACTIVE"].contains(&x.trim_matches('"'))) { return Err(rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, format!("unknown account state {x}").into())) }
        Ok(if any("HALTED") { "HALTED" } else if any("REDUCING") { "REDUCING" } else { "ACTIVE" })
    }

    fn reserve(&mut self, coin: &str, notional: f64, now: f64, ttl: f64) -> rusqlite::Result<Value> {
        let c = self.read()?;
        if self.recent.is_none() {                    // first request after a start: the entries of the last 60 seconds come from the ledger
            let since = iso_naive(((now - 60.0) * 1e6) as i64);
            let mut q = c.prepare("SELECT opened_at FROM open_positions WHERE opened_at > ?1 UNION ALL SELECT opened_at FROM trades WHERE opened_at > ?1")?;
            let v = q.query_map([since], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            self.recent = Some(v.iter().map(|s| crate::replay::parse_iso(s).map_or_else(|e| { eprintln!("limit server: could not read the entry time — counted as just now: {e}"); now }, |us| us as f64 / 1e6)).collect());
        }
        let mut q = c.prepare("SELECT symbol, size_usd FROM open_positions ORDER BY rowid")?;
        let open = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        self.leases.retain(|l| l.until > now);
        let used: f64 = open.iter().filter(|(s, _)| coin_of(s) == coin).map(|(_, x)| x)
            .chain(self.leases.iter().filter(|l| l.coin == coin).map(|l| &l.notional)).sum();
        if let Some(code) = check_l0(Self::state(&c)?, self.recent.as_mut().unwrap(), &self.lim, used, notional, now) { return Ok(no(code)) }
        let id = self.next;
        self.next += 1;
        self.leases.push(Lease { id, coin: coin.into(), notional, until: now + ttl });
        Ok(json!({"ok": true, "lease": id}))
    }

    pub fn handle(&mut self, line: &str) -> Value {
        let Ok(r) = serde_json::from_str::<Value>(line) else { return no("BAD_REQUEST") };
        let now = r["now"].as_f64().unwrap_or_else(now_s);
        match r["op"].as_str() {
            Some("reserve") => match (r["engine"].as_str(), r["coin"].as_str(), r["notional"].as_f64()) {
                (Some(e), Some(c), Some(n)) if !e.is_empty() && !c.is_empty() => self.reserve(&coin_of(c), n, now, r["ttl"].as_f64().unwrap_or(TTL_S)).unwrap_or_else(|x| {
                    eprintln!("limit server: ledger read failed — entries blocked: {x}");
                    no("LEDGER_ERROR")
                }),
                _ => no("BAD_REQUEST"),
            },
            // commit = after the row is in the ledger, release = the fill failed. Either way only the reservation goes. ok:false = it had expired already.
            Some("commit" | "release") => {
                let id = r["lease"].as_u64();
                self.leases.retain(|l| l.until > now);
                let had = self.leases.iter().any(|l| Some(l.id) == id);
                self.leases.retain(|l| Some(l.id) != id);
                json!({"ok": had})
            }
            _ => no("BAD_REQUEST"),
        }
    }
}
