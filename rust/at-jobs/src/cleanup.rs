//! 오래된 줄 지우기 — 사건(events) 90일, 진입 막힘(risk_blocks) 30일. 다른 표는 건드리지 않는다.
use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::time::Duration;

pub fn run(db: &Path) -> Result<String, String> {
    let e = |x: rusqlite::Error| format!("{}: {x}", db.display());
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(e)?;      // 원장이 없으면 오류 — 새로 만들어 놓고 '0줄 지움' 이라 하지 않는다
    c.busy_timeout(Duration::from_secs(10)).map_err(e)?;
    let mut said = vec![];
    for (table, at, days) in [("events", "timestamp", 90), ("risk_blocks", "blocked_at", 30)] {
        if c.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?", [table], |r| r.get::<_, i64>(0)).map_err(e)? == 0 { said.push(format!("no table {table}")); continue }
        // 원장의 시각은 'T' 로 이은 UTC 글자다 — datetime() 의 빈칸 모양과 견주면 경계 날 하루치가 남는다
        let n = c.execute(&format!("DELETE FROM {table} WHERE {at} < strftime('%Y-%m-%dT%H:%M:%S', 'now', '-{days} days')"), []).map_err(e)?;
        let left: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).map_err(e)?;
        said.push(format!("{table} older than {days} days: {n} rows deleted ({left} left)"));
    }
    Ok(said.join(" · "))
}
