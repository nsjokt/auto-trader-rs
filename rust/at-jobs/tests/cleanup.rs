//! Clearing old events: the boundary, other tables stay, no ledger = failure.
use at_jobs::cleanup::run;
use rusqlite::Connection;

#[test]
fn removes_only_what_is_old() {
    let p = std::env::temp_dir().join(format!("at_cleanup_{}.db", std::process::id()));
    std::fs::remove_file(&p).ok();
    assert!(run(&p).is_err() && !p.exists());
    let c = Connection::open(&p).unwrap();
    c.execute_batch("CREATE TABLE events (id INTEGER PRIMARY KEY, timestamp TEXT); CREATE TABLE trades (closed_at TEXT); INSERT INTO trades VALUES ('2020-01-01T00:00:00')").unwrap();
    assert!(run(&p).unwrap().contains("no table risk_blocks"));
    c.execute_batch("CREATE TABLE risk_blocks (blocked_at TEXT)").unwrap();
    for ago in ["-91 days", "-90 days', '-1 minutes", "-90 days', '+1 minutes", "-31 days", "-1 days"] {
        for (t, k) in [("events", "timestamp"), ("risk_blocks", "blocked_at")] { c.execute_batch(&format!("INSERT INTO {t} ({k}) VALUES (strftime('%Y-%m-%dT%H:%M:%S', 'now', '{ago}') || '.123456')")).unwrap() }
    }
    assert_eq!(run(&p).unwrap(), "events older than 90 days: 2 rows deleted (3 left) · risk_blocks older than 30 days: 4 rows deleted (1 left)");
    assert_eq!(c.query_row("SELECT COUNT(*) FROM trades", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    std::fs::remove_file(p).ok();
}
