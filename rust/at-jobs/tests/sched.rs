//! The job runner: reading the timetable in Korean time, overlaps, missed turns, time limits, records and failure alerts.
use at_jobs::sched::{hits, when, Job, Sched, When, JOBS};
use at_runtime::replay::parse_iso;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

fn dir(n: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("at_sched_{n}_{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}
/// Korean time → epoch s
fn kst(s: &str) -> f64 { (parse_iso(&format!("{s}:00")).unwrap() / 1_000_000 - 9 * 3600) as f64 }
fn on(w: &str, at: &str) -> bool { let When::Cron(c) = when(w).unwrap() else { panic!() }; hits(&c, kst(at) as i64 / 60) }
fn job(when: &'static str, cmd: &'static str) -> Job { Job { label: "x", when, cmd, log: "" } }
fn sched(d: &Path, j: Job, now: f64) -> Sched { Sched::new(&[j], d.into(), "/bin/echo".into(), d.join("box"), now).unwrap() }
fn settle(s: &mut Sched, now: f64) { let t = Instant::now(); while s.running() > 0 { s.reap(now); assert!(t.elapsed() < Duration::from_secs(10)); std::thread::sleep(Duration::from_millis(5)) } }
fn log(d: &Path) -> String { std::fs::read_to_string(d.join("logs/scheduler_x.log")).unwrap_or_default() }
fn alerts(d: &Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(d.join("box")).map(|r| r.map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap()).collect()).unwrap_or_default();
    v.sort();
    v
}

#[test]
fn cron_is_korean_time() {
    assert!(on("20 6 * * *", "2026-12-26T06:20") && !on("20 6 * * *", "2026-12-26T06:21") && !on("20 6 * * *", "2026-12-26T15:20"));
    assert!(on("2 1,5,9 * * *", "2026-12-26T05:02") && !on("2 1,5,9 * * *", "2026-12-26T06:02"));
    assert!(on("0 9 * * 1", "2026-12-28T09:00") && !on("0 9 * * 1", "2026-12-27T09:00"));                      // Monday
    assert!(on("0 0 * * 1", "2026-12-28T00:00"));                                                              // still Sunday in UTC
    assert!(on("0 3 * * 0", "2026-12-27T03:00") && on("0 0 1 * *", "2027-01-01T00:00") && !on("0 0 1 * *", "2026-12-31T00:00"));
    let days: Vec<_> = (22..=28).filter(|d| on("30 1 * * 2-6", &format!("2026-12-{d}T01:30"))).collect();
    assert_eq!(days, [22, 23, 24, 25, 26]);                                                                    // Tue–Sat
    assert!(on("0 0 29 2 *", "2028-02-29T00:00"));
    for bad in ["", "0 0 * *", "60 0 * * *", "0 24 * * *", "0 0 0 * *", "0 0 * * 7", "0 0 * * 5-2", "x 0 * * *", "every 0", "every x"] { assert!(when(bad).is_err(), "{bad}") }
}

#[test]
fn table_is_readable_and_complete() {
    let mut l: Vec<_> = JOBS.iter().map(|j| { when(j.when).unwrap(); j.label }).collect();
    l.sort();
    l.dedup();
    assert_eq!(l.len(), JOBS.len());
    assert!(JOBS.iter().all(|j| j.cmd.starts_with("at-jobs ")), "there is no Python in the image");
    assert!(["collect_top_n", "report_daily", "livejudge", "livejudgepos", "livejudgesns", "livejudgeus", "judgewatch", "paritywatch"].iter().all(|x| l.contains(x)));                             // records that cannot be had again · the daily report · judgement ledgers · watches
    for gone in ["screener", "screener_refresh", "candidatesshadow", "dvolshadow", "delistwatch", "btc_consensus", "gatewatch", "bithumbnotices", "e1shadow", "volmomshadow", "madistshadow", "bybitfetch", "autofetch", "okxrefresh", "exchfunding", "fxfetch", "usintraday", "frozenaudit"] { assert!(!l.contains(&gone), "{gone}") }      // removed with the user's approval on 12-26
}

#[test]
fn cron_runs_once_even_after_a_long_sleep() {
    let d = dir("cron");
    let mut s = sched(&d, job("20 6 * * *", "echo hi"), kst("2026-12-26T06:20") + 1.0);
    s.step(kst("2026-12-26T06:20") + 2.0);                                                                     // the turn of the very minute it started has passed
    assert_eq!(s.running(), 0);
    s.step(kst("2026-12-27T06:19") + 59.0);
    assert_eq!(s.running(), 0);
    s.step(kst("2026-12-27T06:20"));
    settle(&mut s, 0.0);
    s.step(kst("2026-12-27T06:20") + 30.0);
    settle(&mut s, 0.0);
    assert_eq!(log(&d), "hi\n");
    s.step(kst("2026-12-30T12:00"));                                                                           // sleeps three days and wakes = once
    settle(&mut s, 0.0);
    s.step(kst("2026-12-30T12:01"));
    assert_eq!((s.running(), log(&d).as_str()), (0, "hi\nhi\n"));
}

#[test]
fn interval_starts_after_one_gap_and_keeps_its_grid() {
    let d = dir("every");
    let mut s = sched(&d, job("every 300", "echo hi"), 1000.0);
    for (t, n) in [(1000.0, 0), (1299.0, 0), (1300.0, 1), (1301.0, 1), (1599.0, 1), (1601.0, 2), (1899.0, 2), (1900.0, 3), (5000.0, 4), (5001.0, 4), (5199.0, 4), (5200.0, 5)] {
        s.step(t);
        settle(&mut s, t);
        assert_eq!(log(&d).lines().count(), n, "{t}");
    }
}

#[test]
fn same_job_does_not_overlap() {
    let d = dir("overlap");
    std::fs::write(d.join("slow.sh"), "echo start\nwhile [ ! -e go ]; do sleep 0.02; done\necho end\n").unwrap();
    let mut s = sched(&d, job("every 10", "sh slow.sh"), 0.0);
    s.step(10.0);
    let t = Instant::now();
    while log(&d) != "start\n" { assert!(t.elapsed() < Duration::from_secs(10)); std::thread::sleep(Duration::from_millis(5)) }
    s.step(20.0);
    s.step(30.0);
    assert_eq!((s.running(), log(&d).as_str()), (1, "start\n"));
    std::fs::write(d.join("go"), "").unwrap();
    settle(&mut s, 31.0);
    s.step(39.0);                                                                                              // a skipped turn is not made up for later
    assert_eq!((s.running(), log(&d).as_str()), (0, "start\nend\n"));
    s.step(40.0);
    settle(&mut s, 40.0);
    assert_eq!(log(&d), "start\nend\nstart\nend\n");
}

#[test]
fn failure_is_told_once_in_six_hours() {
    let d = dir("fail");
    std::fs::write(d.join("f.sh"), "echo the reason >&2; exit 3\n").unwrap();
    let mut s = sched(&d, job("every 3600", "sh f.sh"), 0.0);
    for h in 1..=7 { let t = h as f64 * 3600.0; s.step(t); settle(&mut s, t) }
    let a = alerts(&d);
    assert_eq!(a.len(), 2, "{a:?}");                                                                           // 1 h and 7 h
    assert!(a[0].contains("job `x` failed (rc=3)") && a[0].contains("\"level\":\"error\"") && a[0].contains("\"source\":\"scheduler\""));
    assert_eq!(log(&d).lines().count(), 7);
}

/// The alert holds the reason (the end of what this run printed), and when the reason changes it does not wait 6 hours (but at most once an hour).
#[test]
fn failure_alert_says_why() {
    let d = dir("why");
    std::fs::write(d.join("f.sh"), "echo 'ledger late: '$(cat why) >&2; exit 1\n").unwrap();
    let mut s = sched(&d, job("every 300", "sh f.sh"), 0.0);
    let mut go = |t: f64, why: &str| { std::fs::write(d.join("why"), why).unwrap(); s.step(t); settle(&mut s, t); alerts(&d) };
    assert_eq!(go(300.0, "round 01h").len(), 1);
    assert_eq!(go(600.0, "round 05h").len(), 1);
    assert_eq!(go(3900.0, "round 01h").len(), 1);
    let a = go(4.0 * 3600.0 + 300.0, "round 05h");
    let of = |w: &str| a.iter().filter(|x| x.contains(w)).count();
    assert_eq!((a.len(), of("round 01h"), of("round 05h")), (2, 1, 1), "{a:?}");      // each alert holds only what this run printed
}

#[test]
fn missing_program_and_signal_are_failures() {
    let d = dir("exc");
    let mut s = sched(&d, job("every 10", "no-such-program-x a"), 0.0);
    s.step(10.0);
    assert!(s.running() == 0 && alerts(&d)[0].contains("(rc=exc) — no-such-program-x"));
    let d = dir("sig");
    std::fs::write(d.join("k.sh"), "kill -9 $$\n").unwrap();
    let mut s = sched(&d, job("every 10", "sh k.sh"), 0.0);
    s.step(10.0);
    settle(&mut s, 10.0);
    assert!(alerts(&d)[0].contains("(rc=-9)"));
}

#[test]
fn timeout_kills_the_whole_group() {
    let d = dir("limit");
    std::fs::write(d.join("t.sh"), "(sleep 1.2; echo child > late) &\nsleep 30\n").unwrap();
    let mut s = sched(&d, job("every 10", "sh t.sh"), 0.0);
    s.limit = Duration::from_millis(300);
    let t = Instant::now();
    s.step(10.0);
    settle(&mut s, 10.0);
    assert!(t.elapsed() >= Duration::from_millis(300) && t.elapsed() < Duration::from_secs(5));
    assert!(alerts(&d)[0].contains("(rc=exc) — ended after the time limit"));
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!d.join("late").exists());
}

#[test]
fn quiet_job_marks_its_time_and_big_log_rotates() {
    let d = dir("log");
    std::fs::create_dir_all(d.join("logs")).unwrap();
    let f = d.join("logs/scheduler_x.log");
    std::fs::write(&f, "old record\n").unwrap();
    std::fs::File::options().append(true).open(&f).unwrap().set_modified(SystemTime::UNIX_EPOCH).unwrap();
    let mut s = sched(&d, job("every 10", "true"), 0.0);
    s.step(10.0);
    settle(&mut s, 10.0);
    assert!(f.metadata().unwrap().modified().unwrap().elapsed().unwrap() < Duration::from_secs(60));
    assert_eq!(log(&d), "old record\n");
    std::fs::File::options().append(true).open(&f).unwrap().set_len(10 * 1024 * 1024 + 1).unwrap();
    s.step(20.0);
    settle(&mut s, 20.0);
    assert_eq!((f.metadata().unwrap().len(), d.join("logs/scheduler_x.log.1").metadata().unwrap().len()), (0, 10 * 1024 * 1024 + 1));
}

/// As a program: a first word at-jobs = itself, it runs in the repository root, and on SIGTERM it waits for running jobs before it ends.
#[test]
fn own_command_runs_through_the_binary() {
    let d = dir("me");
    std::fs::create_dir_all(d.join("data/alert_outbox")).unwrap();
    let mut s = Sched::new(&[job("every 10", "at-jobs flush")], d.clone(), env!("CARGO_BIN_EXE_at-jobs").into(), d.join("box"), 0.0).unwrap();
    s.step(10.0);
    settle(&mut s, 10.0);
    assert!(log(&d).contains("{\"sent\": 0, \"left\": 0, \"dropped\": 0, \"busy\": false}"), "{}", log(&d));
    assert!(d.join("data/alert_outbox/.lock").exists() && alerts(&d).is_empty());
}
