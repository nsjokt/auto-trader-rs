//! Deletes old rows — events after 90 days, blocked entries (risk_blocks) after 30. Other tables are not touched.
use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::time::Duration;

pub fn run(db: &Path) -> Result<String, String> {
    let e = |x: rusqlite::Error| format!("{}: {x}", db.display());
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(e)?;      // no ledger = an error — do not create one and then say '0 rows deleted'
    c.busy_timeout(Duration::from_secs(10)).map_err(e)?;
    let mut said = vec![];
    for (table, at, days) in [("events", "timestamp", 90), ("risk_blocks", "blocked_at", 30)] {
        if c.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?", [table], |r| r.get::<_, i64>(0)).map_err(e)? == 0 { said.push(format!("no table {table}")); continue }
        // Times in the ledger are UTC text joined with 'T' — compared with the space form of datetime(), a day's worth would be left at the boundary
        let n = c.execute(&format!("DELETE FROM {table} WHERE {at} < strftime('%Y-%m-%dT%H:%M:%S', 'now', '-{days} days')"), []).map_err(e)?;
        let left: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).map_err(e)?;
        said.push(format!("{table} older than {days} days: {n} rows deleted ({left} left)"));
    }
    Ok(said.join(" · "))
}
