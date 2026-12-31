//! The ledger (SQLite) — same tables and value shapes as the old Python core/risk_manager (trades, open_positions) and exchanges/paper (paper_state).
//! Writing = one thread of its own: BEGIN IMMEDIATE per job, tried again when locked, returns only after the commit (or the failure) is known.
//! Who owns an engine = engine_leases (owner, heartbeat) — same table and rules as the old Python core/engine_lease.py.
use crate::risk::RestoredOpen;
use rusqlite::{params, Connection, ErrorCode, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::Value;
use std::cell::RefCell;
use std::path::Path;
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub type Res<T> = Result<T, String>;
pub(crate) type Job = Box<dyn Fn(&Transaction) -> rusqlite::Result<usize> + Send>;
#[derive(Clone, Copy)]
pub(crate) enum Db { Trades, Paper, Both }

const BUSY: Duration = Duration::from_millis(5000);
const TRIES: usize = 6;                          // 5 seconds waiting for the lock × 6 = 30 seconds at most

const TRADES_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS trades (id INTEGER PRIMARY KEY AUTOINCREMENT, engine TEXT NOT NULL, symbol TEXT NOT NULL, trade_type TEXT NOT NULL,
  size_usd REAL NOT NULL, pnl_usd REAL NOT NULL, capital_after REAL NOT NULL, opened_at TIMESTAMP NOT NULL, closed_at TIMESTAMP NOT NULL, metadata TEXT,
  instrument_id TEXT, asset_class TEXT, venue TEXT, currency TEXT, quantity REAL);
CREATE TABLE IF NOT EXISTS open_positions (position_id TEXT PRIMARY KEY, engine TEXT NOT NULL, symbol TEXT NOT NULL, trade_type TEXT NOT NULL,
  size_usd REAL NOT NULL, opened_at TIMESTAMP NOT NULL, sector TEXT, engine_state TEXT);
CREATE TABLE IF NOT EXISTS risk_blocks (id INTEGER PRIMARY KEY AUTOINCREMENT, blocked_at TIMESTAMP NOT NULL, engine TEXT NOT NULL, layer TEXT NOT NULL,
  reason TEXT NOT NULL, metrics TEXT, code TEXT);
CREATE TABLE IF NOT EXISTS engine_leases (engine TEXT PRIMARY KEY, owner TEXT NOT NULL, runtime TEXT NOT NULL, pid INTEGER NOT NULL, heartbeat REAL NOT NULL);
CREATE TABLE IF NOT EXISTS strategy_state (slot TEXT PRIMARY KEY, data TEXT NOT NULL, updated TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS wallet_copy (state_key TEXT PRIMARY KEY, state_json TEXT NOT NULL, updated_at TEXT NOT NULL);";
/// Requests for manual paper orders (M91 step 3) — the screen (at-web) adds a row, the manual engine handles it. created_at = epoch seconds.
pub const MANUAL_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS manual_orders (id TEXT PRIMARY KEY, kind TEXT NOT NULL, coin TEXT, side TEXT, usd REAL, stop_pct REAL, position_id TEXT, state TEXT NOT NULL DEFAULT 'new', reason TEXT, created_at REAL NOT NULL, done_at REAL);";
const PAPER_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS paper_state (state_key TEXT PRIMARY KEY, state_json TEXT NOT NULL, updated_at TEXT NOT NULL);";

/// The wallet file + a copy inside the ledger. With both files in WAL each file commits on its own → dying in between leaves only the wallet old → when the copy in the ledger is newer, the copy is right (see state).
fn save_both(t: &Transaction, ws: &[[String; 3]]) -> rusqlite::Result<usize> {
    for w in ws {
        t.execute("INSERT OR REPLACE INTO main.wallet_copy (state_key, state_json, updated_at) VALUES (?, ?, ?)", params![w[0], w[1], w[2]])?;
        t.execute("INSERT OR REPLACE INTO wallet.paper_state (state_key, state_json, updated_at) VALUES (?, ?, ?)", params![w[0], w[1], w[2]])?;
    }
    Ok(ws.len())
}
fn wallet_rows(ws: Vec<(&str, Value)>) -> Res<Vec<[String; 3]>> {
    if let Some((k, v)) = ws.iter().find(|w| blank(&w.1)) { return Err(format!("wallet {k}: holds a value that is not a number, not saved {v}")) }      // if it were saved, the next start could not read it and could not close what is held
    Ok(slot_rows(&ws))
}
/// Is there an empty value (null) inside — what is not a number (NaN, infinity) becomes null in JSON.
fn blank(v: &Value) -> bool { match v { Value::Null => true, Value::Array(a) => a.iter().any(blank), Value::Object(o) => o.values().any(blank), _ => false } }

fn slot_rows(s: &[(&str, Value)]) -> Vec<[String; 3]> {
    let at = crate::replay::iso_naive((now_s() * 1e6) as i64);
    s.iter().map(|(k, v)| [k.to_string(), v.to_string(), at.clone()]).collect()
}
fn save_slots(t: &Transaction, s: &[[String; 3]]) -> rusqlite::Result<()> {
    for x in s { t.execute("INSERT OR REPLACE INTO main.strategy_state (slot, data, updated) VALUES (?, ?, ?)", params![x[0], x[1], x[2]])?; }
    Ok(())
}

fn connect(p: &Path) -> Res<Connection> {
    let c = Connection::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    c.busy_timeout(BUSY).map_err(|e| e.to_string())?;
    let mode: String = c.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0)).map_err(|e| format!("{} WAL: {e}", p.display()))?;
    if mode != "wal" { return Err(format!("{}: did not change to WAL ({mode})", p.display())) }      // sqlite reports no error when it cannot change, it only answers the present mode
    Ok(c)
}

fn locked(e: &rusqlite::Error) -> bool { matches!(e.sqlite_error_code(), Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)) }

fn commit(c: &mut Connection, job: &Job) -> Res<usize> {
    let mut last = String::new();
    for _ in 0..TRIES {
        let r = c.transaction_with_behavior(TransactionBehavior::Immediate).and_then(|t| { let n = job(&t)?; t.commit()?; Ok(n) });   // a failure rolls back (drop)
        match r { Ok(n) => return Ok(n), Err(e) if locked(&e) => last = e.to_string(), Err(e) => return Err(format!("ledger write: {e}")) }
    }
    Err(format!("ledger write: the lock is not released — {last}"))
}

/// Handle of the ledger. When dropped, the writing thread finishes the jobs left and ends.
pub struct Ledger { tx: Option<Sender<(Db, Job, Sender<Res<usize>>)>>, th: Option<std::thread::JoinHandle<()>>, pub(crate) read: Connection, paper: Connection,
                   seat: RefCell<Option<(String, String)>>, filled: RefCell<Vec<OrderFill>> }      // orders filled but not yet written — they go in with the next save of the wallet
type OrderFill = (String, String, [f64; 3], String);      // (id, position, [average price, quantity, fee], time of the fill)

pub struct Restored { pub total_pnl: f64, pub engine_pnl: f64, pub open: Vec<RestoredOpen> }

impl Ledger {
    pub fn open(trades: &Path, paper: &Path) -> Res<Self> {
        let (mut wt, mut wp) = (connect(trades)?, connect(paper)?);
        commit(&mut wt, &(Box::new(|t: &Transaction| t.execute_batch(TRADES_SCHEMA).and_then(|_| t.execute_batch(crate::orders::SCHEMA)).map(|_| 0usize)) as Job))?;
        commit(&mut wp, &(Box::new(|t: &Transaction| t.execute_batch(PAPER_SCHEMA).map(|_| 0usize)) as Job))?;
        let mut wb = connect(trades)?;                    // both files in one transaction (if either fails, both stay as they were)
        wb.execute("ATTACH DATABASE ? AS wallet", [paper.to_string_lossy()]).map_err(|e| format!("{}: {e}", paper.display()))?;
        let (tx, rx) = channel::<(Db, Job, Sender<Res<usize>>)>();
        let th = std::thread::Builder::new().name("ledger-writer".into()).spawn(move || {
            for (db, job, back) in rx {
                let r = commit(match db { Db::Trades => &mut wt, Db::Paper => &mut wp, Db::Both => &mut wb }, &job);
                let _ = back.send(r);      // the receiver waits inside write — if it is gone its thread is dead already and there is nobody to tell
            }
        }).map_err(|e| e.to_string())?;
        Ok(Ledger { tx: Some(tx), th: Some(th), read: connect(trades)?, paper: connect(paper)?, seat: RefCell::default(), filled: RefCell::default() })
    }

    pub(crate) fn write(&self, db: Db, job: Job) -> Res<usize> {
        let (a, b) = channel();
        self.tx.as_ref().unwrap().send((db, job, a)).map_err(|_| "the ledger writer thread is dead")?;
        b.recv().map_err(|_| "the ledger writer thread is dead".to_string())?
    }

    /// The seat of the program that saves wallets and positions through this ledger — once it is lost, saving fails (so that one that froze and woke up does not overwrite the wallet with an old one).
    pub fn sit(&self, engine: &str, owner: &str) { *self.seat.borrow_mut() = Some((engine.into(), owner.into())) }
    /// One "sending" row before anything is sent.
    pub fn order_new(&self, id: &str, o: &crate::orders::Order, decided: &str, sent: &str, lease: Option<(String, String)>) -> Res<()> {
        let (a, want) = ([id, o.engine, o.pid, o.inst, o.symbol, if o.buy { "buy" } else { "sell" }, o.why, o.unit, decided, sent].map(String::from), o.want);
        self.write(Db::Trades, Box::new(move |t| {
            if let Some((e, w)) = &lease { if t.execute("UPDATE engine_leases SET heartbeat = ? WHERE engine = ? AND owner = ?", params![now_s(), e, w])? != 1 { return Err(rusqlite::Error::QueryReturnedNoRows) } }      // not sent when the seat was lost while waiting for the lock
            let sent = if lease.is_some() { crate::replay::iso_naive((now_s() * 1e6) as i64) } else { a[9].clone() };      // the time after waiting for the lock
            t.execute("INSERT INTO orders (id, engine, position_id, instrument_id, symbol, side, purpose, unit, decided_at, sent_at, want, state) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'sending')",
            params![a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], sent, want]) })).map(|_| ())
    }
    /// State changes that leave the wallet alone (unknown, partial, rejected, not sent). A move that is not allowed = an error.
    pub fn order_set(&self, id: &str, to: &str, reason: Option<String>) -> Res<()> {
        let (id, to, from) = (id.to_string(), to.to_string(), crate::orders::sources(to));
        self.write(Db::Trades, Box::new(move |t| {
            if t.execute(&format!("UPDATE orders SET state = ?, reason = ? WHERE id = ? AND state IN ({from})"), params![to, reason, id])? != 1 { return Err(rusqlite::Error::QueryReturnedNoRows) }
            Ok(1)
        })).map(|_| ())
    }
    /// A fill: only noted now, written together with the wallet and the position.
    pub fn order_filled(&self, id: &str, pid: &str, parts: [f64; 3], at: &str) { self.filled.borrow_mut().push((id.into(), pid.into(), parts, at.into())) }
    fn order_rows(&self) -> impl Fn(&Transaction) -> rusqlite::Result<()> + Send + 'static {
        let (v, from, seat) = (self.filled.take(), crate::orders::sources("filled"), self.seat.borrow().clone());
        move |t| {
            if let Some((e, w)) = &seat { t.query_row("SELECT 1 FROM main.engine_leases WHERE engine = ? AND owner = ?", [e, w], |_| Ok(()))? }
            for (id, pid, p, at) in &v {
                let now = crate::replay::iso_naive((now_s() * 1e6) as i64);
                if t.execute(&format!("UPDATE orders SET state = 'filled', position_id = ?, avg_price = ?, filled = ?, fee = ?, filled_at = ?, saved_at = ? WHERE id = ? AND state IN ({from})"),
                             params![pid, p[0], p[1], p[2], at, now, id])? != 1 { return Err(rusqlite::Error::QueryReturnedNoRows) }
            }
            Ok(())
        }
    }
    /// Restart: closes orders that never ended (the wallet comes back from the ledger, so those orders never happened). Returns how many.
    pub fn orders_reset(&self, engine: &str) -> Res<usize> {
        let e = engine.to_string();
        self.write(Db::Trades, Box::new(move |t| t.execute("UPDATE orders SET state = 'not_sent', reason = 'restarted — not applied to the wallet' WHERE engine = ? AND state IN ('sending', 'accepted', 'partial', 'unknown')", [&e])))
    }

    /// Entry = position row + wallets (all the engine holds) + the strategy state slots that change with it, in one transaction.
    #[allow(clippy::too_many_arguments)]
    pub fn register_open(&self, pid: &str, engine: &str, symbol: &str, trade_type: &str, size: f64, opened_at: &str, sector: &str, state: &Value, wallets: Vec<(&str, Value)>, slots: &[(&str, Value)]) -> Res<()> {
        let w = wallet_rows(wallets)?;
        let (a, st) = ([pid, engine, symbol, opened_at, sector, trade_type].map(String::from), state.to_string());
        let (slots, orders) = (slot_rows(slots), self.order_rows());
        self.write(Db::Both, Box::new(move |t| {
            orders(t)?;
            save_both(t, &w)?;
            save_slots(t, &slots)?;
            t.execute("INSERT OR REPLACE INTO open_positions (position_id, engine, symbol, trade_type, size_usd, opened_at, sector, engine_state) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                      params![a[0], a[1], a[2], a[5], size, a[3], a[4], st])
        })).map(|_| ())
    }

    /// Close = delete the position + record the trade + wallets in one transaction (failed = the close never happened → the restart decides again. Dying between the commits of the two files: the ledger is done first and the wallet comes back from the copy — save_both). row = columns of the trades table.
    /// P&L without a position (trade_type = adjustment, rebalancing) also goes here — pid is empty, metadata is JSON as in the Python record_adjustment. slots = the strategy state slots that change with it.
    pub fn record_close(&self, pid: &str, row: &Value, wallets: Vec<(&str, Value)>, slots: &[(&str, Value)]) -> Res<()> {
        let w = wallet_rows(wallets)?;
        let (pid, r, meta) = (pid.to_string(), row.clone(), if row["trade_type"] == "adjustment" { row["metadata"].to_string() } else { py_repr(&row["metadata"]) });
        let (slots, orders) = (slot_rows(slots), self.order_rows());
        self.write(Db::Both, Box::new(move |t| {
            orders(t)?;
            save_both(t, &w)?;
            save_slots(t, &slots)?;
            if t.execute("DELETE FROM open_positions WHERE position_id = ?", [&pid])? != 1 && !pid.is_empty() { return Err(rusqlite::Error::QueryReturnedNoRows) }      // another process has closed it already → do not write it twice, start again from the ledger
            let s = |k: &str| r[k].as_str().map(String::from);
            t.execute("INSERT INTO trades (engine, symbol, trade_type, size_usd, pnl_usd, capital_after, opened_at, closed_at, metadata, instrument_id, asset_class, venue, currency, quantity)
                       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![s("engine"), s("symbol"), s("trade_type"), r["size_usd"].as_f64(), r["pnl_usd"].as_f64(), r["capital_after"].as_f64(), s("opened_at"),
                        s("closed_at"), meta, s("instrument_id"), s("asset_class"), s("venue"), s("currency"), r["quantity"].as_f64()])
        })).map(|_| ())
    }

    pub fn record_block(&self, at: &str, engine: &str, layer: &str, reason: &str, code: &str) -> Res<()> {
        let a = [at, engine, layer, reason, code].map(String::from);
        self.write(Db::Trades, Box::new(move |t| t.execute("INSERT INTO risk_blocks (blocked_at, engine, layer, reason, code) VALUES (?, ?, ?, ?, ?)", params![a[0], a[1], a[2], a[3], a[4]]))).map(|_| ())
    }

    /// Several wallets + strategy state slots + engine_state of an open position in one transaction (transfer between wallets, a close of which only one leg went through).
    pub fn save_all(&self, wallets: Vec<(&str, Value)>, slots: &[(&str, Value)], pos: Option<(&str, &Value)>) -> Res<()> {
        let w = wallet_rows(wallets)?;
        let (slots, pos) = (slot_rows(slots), pos.map(|(p, v)| (p.to_string(), v.to_string())));
        let orders = self.order_rows();
        self.write(Db::Both, Box::new(move |t| {
            orders(t)?;
            save_slots(t, &slots)?;
            if let Some((p, v)) = &pos {
                if t.execute("UPDATE main.open_positions SET engine_state = ? WHERE position_id = ?", params![v, p])? != 1 { return Err(rusqlite::Error::QueryReturnedNoRows) }
            }
            save_both(t, &w)
        })).map(|_| ())
    }
    /// One slot of paper_state (the state JSON of one wallet).
    pub fn save_state(&self, key: &str, v: &Value) -> Res<()> {
        let w = wallet_rows(vec![(key, v.clone())])?.remove(0);
        self.write(Db::Paper, Box::new(move |t| t.execute("INSERT OR REPLACE INTO paper_state (state_key, state_json, updated_at) VALUES (?, ?, ?)", params![w[0], w[1], w[2]]))).map(|_| ())
    }

    /// State of a wallet: the newer of the wallet file and the copy in the ledger (compares ISO times).
    pub fn state(&self, key: &str) -> Res<Option<Value>> {
        let get = |c: &Connection, t: &str| c.query_row(&format!("SELECT updated_at, state_json FROM {t} WHERE state_key = ?"), [key], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .optional().map_err(|x| format!("ledger read: {x}"));
        let (file, copy) = (get(&self.paper, "paper_state")?, get(&self.read, "wallet_copy")?);
        file.max(copy).map(|(_, s)| serde_json::from_str(&s).map_err(|x| format!("wallet {key}: {x}"))).transpose()
    }

    /// Restoring after a restart: sums of realised P&L (account; engine — closed after since) and the open positions (all engines).
    /// also = name of the adjustment rows counted in the engine's book (rebalancing). None = the engine name.
    pub fn restore(&self, engine: &str, also: &str, since: &str) -> Res<Restored> {
        let e = |x: rusqlite::Error| format!("ledger read: {x}");
        let total_pnl = self.read.query_row("SELECT COALESCE(SUM(pnl_usd), 0.0) FROM trades", [], |r| r.get(0)).map_err(e)?;
        let engine_pnl = self.read.query_row("SELECT COALESCE(SUM(pnl_usd), 0.0) FROM trades WHERE engine IN (?, ?) AND closed_at >= ?", [engine, also, since], |r| r.get(0)).map_err(e)?;
        let mut q = self.read.prepare("SELECT position_id, engine, symbol, size_usd, opened_at, engine_state FROM open_positions ORDER BY rowid").map_err(e)?;
        let open = q.query_map([], |r| Ok(RestoredOpen { pid: r.get(0)?, engine: r.get(1)?, symbol: r.get(2)?, size_usd: r.get(3)?, opened_at: r.get(4)?, state: r.get(5)? }))
            .map_err(e)?.collect::<rusqlite::Result<Vec<_>>>().map_err(e)?;
        Ok(Restored { total_pnl, engine_pnl, open })
    }

    /// Has this engine ever used its wallet: something open, or trades after since (when the wallet was made).
    pub fn used(&self, engine: &str, since: &str) -> Res<bool> {
        self.read.query_row("SELECT EXISTS(SELECT 1 FROM open_positions WHERE engine = ?1) OR EXISTS(SELECT 1 FROM trades WHERE engine = ?1 AND closed_at >= ?2)", [engine, since], |r| r.get(0)).map_err(|x| format!("ledger read: {x}"))
    }

    /// The coins of this engine that are open in the ledger.
    pub fn open_symbols(&self, engine: &str) -> Res<Vec<String>> {
        let e = |x: rusqlite::Error| format!("ledger read: {x}");
        let mut q = self.read.prepare("SELECT symbol FROM open_positions WHERE engine = ? ORDER BY rowid").map_err(e)?;
        let v = q.query_map([engine], |r| r.get(0)).map_err(e)?.collect::<rusqlite::Result<_>>().map_err(e);
        v
    }

    /// One slot of strategy state (same table and shape as the Python RiskManager.save/load_strategy_state).
    pub fn save_strategy_state(&self, slot: &str, v: &Value, at: &str) -> Res<()> {
        let a = [slot.to_string(), v.to_string(), at.to_string()];
        self.write(Db::Trades, Box::new(move |t| t.execute("INSERT OR REPLACE INTO strategy_state (slot, data, updated) VALUES (?, ?, ?)", params![a[0], a[1], a[2]]))).map(|_| ())
    }
    pub fn strategy_state(&self, slot: &str) -> Res<Option<Value>> {
        let js: Option<String> = self.read.query_row("SELECT data FROM strategy_state WHERE slot = ?", [slot], |r| r.get(0)).optional().map_err(|x| format!("ledger read: {x}"))?;
        js.map(|s| serde_json::from_str(&s).map_err(|x| format!("strategy state {slot}: {x}"))).transpose()
    }

    pub fn manual_init(&self) -> Res<()> { self.write(Db::Trades, Box::new(|t| t.execute_batch(MANUAL_SCHEMA).map(|_| 0))).map(|_| ()) }
    /// Manual requests not handled yet (in the order they were added).
    pub fn manual_new(&self) -> Res<Vec<Value>> {
        let e = |x: rusqlite::Error| format!("ledger read: {x}");
        let mut q = self.read.prepare("SELECT id, kind, coin, side, usd, stop_pct, position_id, created_at FROM manual_orders WHERE state = 'new' ORDER BY rowid").map_err(e)?;
        let v = q.query_map([], |r| Ok(serde_json::json!({"id": r.get::<_, String>(0)?, "kind": r.get::<_, String>(1)?, "coin": r.get::<_, Option<String>>(2)?, "side": r.get::<_, Option<String>>(3)?,
            "usd": r.get::<_, Option<f64>>(4)?, "stop_pct": r.get::<_, Option<f64>>(5)?, "position_id": r.get::<_, Option<String>>(6)?, "created_at": r.get::<_, f64>(7)?}))).map_err(e)?.collect::<rusqlite::Result<_>>().map_err(e);
        v
    }
    /// Settles a request (done or rejected). One already settled stays as it is.
    pub fn manual_set(&self, id: &str, state: &str, reason: Option<String>) -> Res<()> {
        let a = [id.to_string(), state.to_string()];
        self.write(Db::Trades, Box::new(move |t| t.execute("UPDATE manual_orders SET state = ?, reason = ?, done_at = ? WHERE id = ? AND state = 'new'", params![a[1], reason, now_s(), a[0]]))).map(|_| ())
    }
    /// Last state of the orders sent for this position id (None if there are none).
    pub fn order_state(&self, pid: &str, purpose: &str) -> Res<Option<String>> {
        self.read.query_row("SELECT state FROM orders WHERE position_id = ? AND purpose = ? ORDER BY rowid DESC LIMIT 1", [pid, purpose], |r| r.get(0)).optional().map_err(|x| format!("ledger read: {x}"))
    }

    /// The last 100 closed trades (newest first): (symbol, entry time, close time, reason).
    pub fn closes(&self, engine: &str) -> Res<Vec<(String, String, String, String)>> {
        let e = |x: rusqlite::Error| format!("ledger read: {x}");
        let mut q = self.read.prepare("SELECT symbol, opened_at, closed_at, COALESCE(metadata, '') FROM trades WHERE engine = ? ORDER BY id DESC LIMIT 100").map_err(e)?;
        let rows = q.query_map([engine], |r| {
            let m: String = r.get(3)?;
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, m.split_once("'reason': '").and_then(|(_, t)| t.split('\'').next()).unwrap_or("").to_string()))
        }).map_err(e)?;
        rows.collect::<rusqlite::Result<_>>().map_err(e)
    }
    /// Wins in a row, counted back from the end of the ledger — by P&L without funding (same rule as the Python core/risk_manager.engine_streak).
    pub fn wins(&self, engine: &str) -> Res<f64> {
        let e = |x: rusqlite::Error| format!("ledger read: {x}");
        let mut q = self.read.prepare("SELECT pnl_usd, COALESCE(metadata, '') FROM trades WHERE engine = ? ORDER BY id DESC").map_err(e)?;
        let mut n = 0.0;
        for r in q.query_map([engine], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, String>(1)?))).map_err(e)? {
            let (pnl, meta) = r.map_err(e)?;
            let fund = match meta.split_once("'funding_usd': ").and_then(|(_, t)| t.split([',', '}']).next()) {
                None => 0.0,                                                            // a trade without funding
                Some(x) => x.trim().parse::<f64>().unwrap_or_else(|e| { eprintln!("{engine}: could not read the funding of a trade record ({e}) — counted as 0 for the losing streak: {meta}"); 0.0 }),
            };
            if pnl - fund > 0.0 { n += 1.0 } else { break }
        }
        Ok(n)
    }

    pub fn total_pnl(&self) -> Res<f64> {
        self.read.query_row("SELECT COALESCE(SUM(pnl_usd), 0.0) FROM trades", [], |r| r.get(0)).map_err(|x| format!("ledger read: {x}"))
    }
    /// The stop switch of screen and messenger (engine_control). No table or no row = not stopped (registry.rs adds them at start).
    pub fn engine_paused(&self, engine: &str) -> Res<bool> {
        let e = |x: rusqlite::Error| format!("ledger read: {x}");
        let has: i64 = self.read.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'engine_control'", [], |r| r.get(0)).map_err(e)?;
        if has == 0 { return Ok(false) }
        Ok(self.read.query_row("SELECT active FROM engine_control WHERE engine_name = ?", [engine], |r| r.get::<_, i64>(0)).optional().map_err(e)? == Some(0))
    }

    /// Takes the lease (free, mine or expired). false = another process holds it → this engine is not run.
    pub fn lease_acquire(&self, engine: &str, owner: &str, now: f64, ttl: f64) -> Res<bool> {
        let (en, ow) = (engine.to_string(), owner.to_string());
        self.write(Db::Trades, Box::new(move |t| t.execute(
            "INSERT INTO engine_leases (engine, owner, runtime, pid, heartbeat) VALUES (?1, ?2, 'rust', ?3, ?4)
             ON CONFLICT(engine) DO UPDATE SET owner = excluded.owner, runtime = excluded.runtime, pid = excluded.pid, heartbeat = excluded.heartbeat
             WHERE engine_leases.owner = excluded.owner OR engine_leases.heartbeat < ?4 - ?5", params![en, ow, std::process::id(), now, ttl]))).map(|n| n == 1)
    }
    /// Seat of this engine: (owner, runtime, last heartbeat). None = the seat is free.
    pub fn lease_row(&self, engine: &str) -> Res<Option<(String, String, f64)>> {
        self.read.query_row("SELECT owner, runtime, heartbeat FROM engine_leases WHERE engine = ?", [engine], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(|x| format!("ledger read: {x}"))
    }
    /// Heartbeat. false = the lease is lost (it expired and another process took it) → stop deciding at once.
    pub fn lease_renew(&self, engine: &str, owner: &str, now: f64) -> Res<bool> {
        let (en, ow) = (engine.to_string(), owner.to_string());
        self.write(Db::Trades, Box::new(move |t| t.execute("UPDATE engine_leases SET heartbeat = ? WHERE engine = ? AND owner = ?", params![now, en, ow]))).map(|n| n == 1)
    }
    pub fn lease_release(&self, engine: &str, owner: &str) -> Res<bool> {
        let (en, ow) = (engine.to_string(), owner.to_string());
        self.write(Db::Trades, Box::new(move |t| t.execute("DELETE FROM engine_leases WHERE engine = ? AND owner = ?", params![en, ow]))).map(|n| n == 1)
    }
}

impl Drop for Ledger {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(t) = self.th.take() { let _ = t.join(); }      // a panic of the writing thread already reached the write waiting then as an error
    }
}

/// It fails only with a clock before 1970 (does not happen).
pub fn now_s() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }

/// Python str(dict) — the metadata column has been in this notation since the Python days, and its readers (at-web ledger.rs, the settlement) take it.
pub fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True".into() } else { "False".into() },
        Value::Number(n) => n.to_string(),
        Value::String(s) => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'").replace('\n', "\\n").replace('\r', "\\r")),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!("{{{}}}", o.iter().map(|(k, x)| format!("{}: {}", py_repr(&Value::String(k.clone())), py_repr(x))).collect::<Vec<_>>().join(", ")),
    }
}
