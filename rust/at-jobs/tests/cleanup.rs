//! 오래된 사건 정리: 경계, 다른 표는 그대로, 원장이 없으면 실패.
use at_jobs::cleanup::run;
use rusqlite::Connection;

#[test]
fn removes_only_what_is_old() {
    let p = std::env::temp_dir().join(format!("at_cleanup_{}.db", std::process::id()));
    std::fs::remove_file(&p).ok();
    assert!(run(&p).is_err() && !p.exists());
    let c = Connection::open(&p).unwrap();
    c.execute_batch("CREATE TABLE events (id INTEGER PRIMARY KEY, timestamp TEXT); CREATE TABLE trades (closed_at TEXT); INSERT INTO trades VALUES ('2020-01-01T00:00:00')").unwrap();
    assert!(run(&p).unwrap().contains("risk_blocks 표 없음"));
    c.execute_batch("CREATE TABLE risk_blocks (blocked_at TEXT)").unwrap();
    for ago in ["-91 days", "-90 days', '-1 minutes", "-90 days', '+1 minutes", "-31 days", "-1 days"] {
        for (t, k) in [("events", "timestamp"), ("risk_blocks", "blocked_at")] { c.execute_batch(&format!("INSERT INTO {t} ({k}) VALUES (strftime('%Y-%m-%dT%H:%M:%S', 'now', '{ago}') || '.123456')")).unwrap() }
    }
    assert_eq!(run(&p).unwrap(), "events 90일 지난 2줄 지움(3줄 남음) · risk_blocks 30일 지난 4줄 지움(1줄 남음)");
    assert_eq!(c.query_row("SELECT COUNT(*) FROM trades", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    std::fs::remove_file(p).ok();
}
