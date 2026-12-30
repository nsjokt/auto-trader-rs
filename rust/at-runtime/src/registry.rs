//! 화면이 읽는 표(M102.1 ②, 설계 D7·D8·D9): 정지 표(engine_control)에 엔진 등록 · 배치 목록(deploy_roster) · 빈 원장에 없는 표 만들기.
//! 표 모양과 글자는 파이썬(core/engine_control.py · core/deploy.py · core/events.py · core/risk_state.py)과 같다 — 화면은 아직 파이썬이 읽는다.
use crate::ledger::{now_s, Db, Ledger, Res};
use crate::replay::{iso_naive, iso_utc};
use rusqlite::params;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS engine_control (engine_name TEXT PRIMARY KEY, strategy_type TEXT, exchange TEXT, coin TEXT, interval TEXT, active INTEGER NOT NULL DEFAULT 1, effective_active INTEGER DEFAULT 1,
  regime_at TEXT, paused_at TEXT, paused_reason TEXT, circuit_breaker_count INTEGER NOT NULL DEFAULT 0, last_event_at TEXT, updated_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS risk_state (id INTEGER PRIMARY KEY, trading_state TEXT NOT NULL DEFAULT 'ACTIVE', reason TEXT, updated_at TEXT NOT NULL, updated_by TEXT);
CREATE TABLE IF NOT EXISTS events (id INTEGER PRIMARY KEY AUTOINCREMENT, timestamp TEXT NOT NULL, event_type TEXT NOT NULL, engine TEXT, coin TEXT, severity TEXT DEFAULT 'info', message TEXT, data TEXT);
CREATE INDEX IF NOT EXISTS idx_events_timestamp ON events(timestamp DESC);
CREATE INDEX IF NOT EXISTS idx_events_type ON events(event_type);
CREATE INDEX IF NOT EXISTS idx_events_engine ON events(engine);
CREATE TABLE IF NOT EXISTS equity_snapshots (at TEXT NOT NULL, engine TEXT NOT NULL, capital REAL, unrealized REAL, equity REAL, reason TEXT, PRIMARY KEY (at, engine));";
/// An engine that is out of the config but still holds something and only closes — the screens know it by this beginning.
const DRAIN: &str = "drain: only closes what a switched-off strategy still holds (no new entries)";
/// The words rows written before 2026-12-30 carry: still a drained engine, not a person's stop.
const DRAIN_KO: &str = "drain: 비활성 전략 잔여 포지션 청산 관리 (no new entries)";
const STALE: &str = "reconcile: stale row, not in the config (#427)";

/// 정지 표 한 줄: (이름, 전략, 거래소, 코인, 봉).
pub type Row = [String; 5];
/// 배치 목록 한 줄.
pub struct Seat { pub failed: bool, pub name: String, pub strategy: String, pub aux: bool, pub state_path: Option<String>, pub interval: String, pub label: String, pub legs: String }

impl Ledger {
    /// 켜진 엔진 등록 + 청산만 남은 엔진 표시 + 설정에 없는 줄 끄기. 사람이 멈춘 것은 그대로 둔다. 반환 = 끈 줄 수.
    pub fn register(&self, on: Vec<Row>, draining: Vec<String>) -> Res<usize> {
        let now = iso_naive((now_s() * 1e6) as i64);
        self.write(Db::Trades, Box::new(move |t| {
            t.execute_batch(SCHEMA)?;
            t.execute("UPDATE engine_control SET paused_reason = ?1 || substr(paused_reason, length(?2) + 1) WHERE substr(paused_reason, 1, length(?2)) = ?2", params![DRAIN, DRAIN_KO])?;
            for r in &on {
                t.execute("INSERT INTO engine_control (engine_name, strategy_type, exchange, coin, interval, active, updated_at) VALUES (?, ?, ?, ?, ?, 1, ?)
                           ON CONFLICT(engine_name) DO UPDATE SET strategy_type = excluded.strategy_type, exchange = excluded.exchange, coin = excluded.coin, interval = excluded.interval, updated_at = excluded.updated_at",
                          params![r[0], r[1], r[2], r[3], r[4], now])?;
                // 설정에서 빠져서 꺼진 것만 다시 켠다. 청산 표시 뒤에 달아 둔 사람의 정지 이유는 되돌려 놓는다
                t.execute("UPDATE engine_control SET active = 1, effective_active = 1, paused_at = NULL, paused_reason = NULL, circuit_breaker_count = 0 WHERE engine_name = ?1 AND active = 0 AND (paused_reason LIKE 'reconcile:%' OR paused_reason = ?2)", params![r[0], DRAIN])?;
                t.execute("UPDATE engine_control SET paused_reason = substr(paused_reason, length(?2) + 4) WHERE engine_name = ?1 AND paused_reason LIKE ?2 || ' ← %'", params![r[0], DRAIN])?;
            }
            for n in &draining {
                t.execute("INSERT INTO engine_control (engine_name, active, effective_active, paused_at, paused_reason, updated_at) VALUES (?1, 0, 0, ?2, ?3, ?2)
                           ON CONFLICT(engine_name) DO UPDATE SET paused_at = excluded.paused_at, updated_at = excluded.updated_at, active = 0, effective_active = 0,
                             paused_reason = CASE WHEN paused_reason LIKE 'drain:%' THEN paused_reason WHEN active = 0 AND paused_reason NOT LIKE 'reconcile:%' THEN excluded.paused_reason || ' ← ' || paused_reason ELSE excluded.paused_reason END",
                          params![n, now, DRAIN])?;
            }
            if on.is_empty() { return Ok(0) }                      // 켜진 엔진이 하나도 없으면 전부 끄지 않는다 — 설정을 잘못 읽은 것일 수 있다
            let names = serde_json::json!(on.iter().map(|r| &r[0]).chain(&draining).collect::<Vec<_>>()).to_string();
            t.execute("UPDATE engine_control SET active = 0, effective_active = 0, paused_at = ?1, paused_reason = ?2, updated_at = ?1 WHERE active = 1 AND engine_name NOT IN (SELECT value FROM json_each(?3))", params![now, STALE, names])
        }))
    }

    /// 배치 목록 전체를 한 번에 바꾼다(읽는 쪽은 반쪽 목록을 보지 않는다).
    pub fn write_roster(&self, rows: Vec<Seat>) -> Res<()> {
        let now = iso_utc((now_s() * 1e6) as i64);
        self.write(Db::Trades, Box::new(move |t| {
            t.execute_batch("DROP TABLE IF EXISTS deploy_roster;
                CREATE TABLE deploy_roster (engine_name TEXT, strategy TEXT, aux INTEGER, drain INTEGER, status TEXT, state_path TEXT, interval TEXT, calendar TEXT, group_label TEXT, updated_at TEXT, legs TEXT);")?;
            for r in &rows {
                t.execute("INSERT INTO deploy_roster VALUES (?, ?, ?, 0, ?, ?, ?, ?, ?, ?, ?)", params![r.name, r.strategy, r.aux, if r.failed { "build_failed" } else { "ok" }, r.state_path.as_ref().filter(|_| !r.failed), (!r.failed).then_some(&r.interval), (r.aux && !r.failed).then_some("US"), r.label, now, r.legs])?;
            }
            Ok(rows.len())
        })).map(|_| ())
    }

    /// 표에 이 이름의 줄이 있나(쓰던 지갑이 사라졌을 때 새로 만들지 않으려고). 표가 아직 없으면 없는 것이다.
    pub fn has(&self, table: &str, col: &str, name: &str) -> Res<bool> {
        let e = |x: rusqlite::Error| format!("ledger read: {x}");
        let has: i64 = self.read.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?", [table], |r| r.get(0)).map_err(e)?;
        if has == 0 { return Ok(false) }
        self.read.query_row(&format!("SELECT COUNT(*) FROM (SELECT 1 FROM {table} WHERE {col} = ? LIMIT 1)"), [name], |r| r.get::<_, i64>(0)).map(|n| n > 0).map_err(e)
    }
}
