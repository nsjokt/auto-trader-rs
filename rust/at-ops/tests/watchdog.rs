//! The Mac's watchdog: called once at a time with fake docker and orbctl — what it revives and what it leaves alone.
use at_ops::stack::{container, SERVICES};
use at_ops::watchdog::Dog;
use std::cell::{Cell, RefCell};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

/// Every container answers as running — changed through ps.txt (lines "name state"), again.<name> (restart count) and gb (free disk).
/// docker is on = the file `on` is there. orbctl start makes `on` (it cannot when `dead` is there). flicker = only the first question gets no answer.
struct World { d: PathBuf, mute: Cell<bool>, now: Cell<f64>, said: RefCell<Vec<(String, String)>> }
fn world(name: &str) -> World {
    let d = std::env::temp_dir().join(format!("at_ops_dog_{name}_{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    for (n, s) in [("docker", "#!/bin/bash\nF=$(dirname \"$0\"); echo \"docker $*\" >> $F/calls\ncase $1 in\n version) [ -e $F/flicker ] && { rm $F/flicker; exit 1; }; [ -e $F/on ];;\n ps) [ -e $F/stall ] && exec sleep 60; if [ $2 = -a ]; then cat $F/ps.txt; else cat $F/sick 2>/dev/null; true; fi;;\n inspect) cat $F/again.$4 2>/dev/null || echo 0;;\n restart) [ ! -e $F/norestart ];;\nesac\n"),
                   ("orbctl", "#!/bin/bash\nF=$(dirname \"$0\"); echo \"orbctl $*\" >> $F/calls\n[ -e $F/dead ] || touch $F/on\n"),
                   ("df", "#!/bin/bash\nF=$(dirname \"$0\"); echo 'Filesystem 1024-blocks Used Available Capacity'; echo \"/dev/disk 482797652 1 $(( $(cat $F/gb 2>/dev/null || echo 50) * 1048576 )) 1%\"\n")] {
        std::fs::write(d.join(n), s).unwrap();
        std::fs::set_permissions(d.join(n), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let w = World { d, mute: Cell::new(false), now: Cell::new(1_798_243_200.0), said: RefCell::new(vec![]) };
    w.put("on", "");
    w.ps(&[]);
    w
}
impl World {
    fn put(&self, k: &str, v: &str) { std::fs::write(self.d.join(k), v).unwrap() }
    /// All running, only those given in that state (empty state = not on the list).
    fn ps(&self, odd: &[(&str, &str)]) { self.put("ps.txt", &SERVICES.iter().filter_map(|s| { let st = odd.iter().find(|o| o.0 == *s).map_or("running", |o| o.1); (!st.is_empty()).then(|| format!("{} {st}\n", container(s))) }).collect::<String>()) }
    fn del(&self, k: &str) { std::fs::remove_file(self.d.join(k)).ok(); }
    fn tick(&self, after: f64) -> i32 {
        self.now.set(self.now.get() + after);
        let (p, now, sleep) = (|n: &str| self.d.join(n).to_string_lossy().into_owned(), || self.now.get(), |s: f64| self.now.set(self.now.get() + s));
        let tell = |l: &str, t: &str| { if self.mute.get() { return Err("the messenger gives no answer".into()) } self.said.borrow_mut().push((l.into(), t.into())); Ok(()) };
        Dog { docker: p("docker"), orbctl: p("orbctl"), df: p("df"), dir: self.d.clone(), pause: self.d.join("paused"), now: &now, sleep: &sleep, tell: &tell }.tick()
    }
    fn count(&self, s: &str) -> usize { std::fs::read_to_string(self.d.join("calls")).unwrap_or_default().lines().filter(|l| l.starts_with(s)).count() }
    fn said(&self) -> Vec<(String, String)> { self.said.take() }
}

#[test]
fn a_dead_engine_is_started_and_told_once() {
    let w = world("dead");
    assert_eq!((w.tick(120.0), w.count("orbctl"), w.said().len()), (0, 0, 0));
    w.put("flicker", "");
    assert_eq!((w.tick(120.0), w.count("orbctl"), w.said().len()), (0, 0, 0), "no answer for a moment");
    w.del("on");
    w.put("paused", "");
    assert_eq!((w.tick(120.0), w.count("orbctl")), (0, 0), "stopped by hand");
    w.del("paused");
    assert_eq!((w.tick(120.0), w.count("orbctl start")), (0, 1));
    let s = w.said();
    assert!(s.len() == 1 && s[0].0 == "warning");
    // Again within 30 minutes: the second says the same and stays silent, the third says something else and goes out at once
    w.del("on"); w.tick(120.0);
    assert!(w.said().is_empty());
    w.del("on"); w.tick(120.0);
    assert!(w.said()[0].1.contains("3 times"));
    // When it cannot be revived, exit code 1 and urgent. Said again every 30 minutes
    w.put("dead", "");
    w.del("on");
    assert_eq!((w.tick(3600.0), w.said()[0].0.as_str()), (1, "emergency"));
    w.tick(120.0);
    assert!(w.said().is_empty());
    w.tick(1800.0);
    assert_eq!(w.said().len(), 1);
    assert_eq!(w.count("orbctl"), w.count("orbctl start"), "stop is not called");
}

#[test]
fn a_sick_container_is_restarted_after_twenty_awake_minutes() {
    let w = world("sick");
    w.put("sick", "autotrader-prod-rustdesk-1\nsomebody-else\n");
    for _ in 0..9 { w.tick(120.0); }
    assert_eq!(w.count("docker restart"), 0);
    w.tick(120.0);
    assert_eq!((w.count("docker restart autotrader-prod-rustdesk-1"), w.count("docker restart")), (1, 1));
    assert_eq!(w.said()[0].0, "warning");
    // When the Mac slept in between, or it got well once, counting starts over
    for _ in 0..9 { w.tick(120.0); }
    w.tick(301.0);
    for _ in 0..8 { w.tick(120.0); }
    w.put("sick", ""); w.tick(120.0);
    w.put("sick", "autotrader-prod-rustdesk-1\n");
    for _ in 0..9 { w.tick(120.0); }
    assert_eq!(w.count("docker restart"), 1);
    w.put("paused", "");
    for _ in 0..12 { w.tick(120.0); }
    assert_eq!(w.count("docker restart"), 1, "being touched by hand");
    w.del("paused");
    w.put("norestart", "");
    for _ in 0..10 { w.tick(120.0); }
    assert_eq!(w.said()[0].0, "emergency");
}

#[test]
fn a_broken_state_file_is_logged_and_docker_still_revived() {
    let w = world("broken");
    w.put("state.json", "{\"wedge\":");
    w.del("on");
    assert_eq!((w.tick(120.0), w.count("orbctl start")), (0, 1));
    assert!(std::fs::read_to_string(w.d.join("watchdog.log")).unwrap().contains("could not read the last state, counting from the start"));
}

/// The whole program the way launchd runs it: given only HOME and PATH, with one thing that hangs at a time.
fn launched(w: &World, limit: &str, more: &[&str]) -> (i32, u64, String) {
    let t = std::time::Instant::now();
    let mut p = std::process::Command::new(env!("CARGO_BIN_EXE_at-ops")).args(["watchdog", "--limit", limit]).args(more).env_clear().envs([("HOME", w.d.to_str().unwrap()), ("PATH", &format!("{}:/usr/bin:/bin", w.d.display()))]).stdout(std::process::Stdio::piped()).spawn().unwrap();
    while p.try_wait().unwrap().is_none() { if t.elapsed().as_secs() > 60 { p.kill().unwrap() } std::thread::sleep(std::time::Duration::from_millis(50)) }      // not ending is the defect to catch here
    let o = p.wait_with_output().unwrap();
    (o.status.code().unwrap_or(-9), t.elapsed().as_secs(), String::from_utf8_lossy(&o.stdout).into_owned())
}
fn pipe(p: PathBuf) { std::fs::create_dir_all(p.parent().unwrap()).unwrap(); assert!(std::process::Command::new("mkfifo").arg(p).status().unwrap().success()) }

/// It ends without the settings file too, and the alert about reviving stays in the outbox.
#[test]
fn it_runs_with_nothing_but_a_home() {
    let w = world("bare");
    w.del("on");
    let (rc, _, out) = launched(&w, "60", &[]);
    assert!(rc == 0 && out.contains("started again") && out.contains("could not read the alert settings") && out.contains("watchdog.env") && out.contains("left 1"), "{rc} {out}");
    assert_eq!(std::fs::read_dir(w.d.join(".cache/auto_trader_watchdog/alert_outbox")).unwrap().filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "json")).count(), 1);
}

/// Reading a pipe nobody writes to hangs without end (the same as waiting for the desktop permission) → it ends by itself at the time limit and writes that down.
#[test]
fn a_read_that_never_returns_ends_at_the_limit() {
    let w = world("hang");
    pipe(w.d.join("env"));
    let (rc, s, out) = launched(&w, "2", &["--env", w.d.join("env").to_str().unwrap()]);
    assert!(rc == 1 && s < 30 && out.contains("could not finish in time"), "{rc} {s} s {out}");
    assert!(std::fs::read_to_string(w.d.join(".cache/auto_trader_watchdog/watchdog.log")).unwrap().contains("could not finish in time"));
    // Even when the log file hangs too
    let w = world("hang2");
    pipe(w.d.join(".cache/auto_trader_watchdog/state.json"));
    pipe(w.d.join(".cache/auto_trader_watchdog/watchdog.log"));
    let (rc, s, _) = launched(&w, "2", &[]);
    assert!(rc == 1 && s < 30, "{rc} {s} s");
}

/// When a docker command hangs only that command is cut off and the watch goes on.
#[test]
fn a_docker_that_never_answers_is_cut_off() {
    let w = world("stall");
    w.put("stall", "");
    let t = std::time::Instant::now();
    assert_eq!(w.tick(120.0), 0);
    assert!((9..40).contains(&t.elapsed().as_secs()), "{:?}", t.elapsed());
    assert!(std::fs::read_to_string(w.d.join("watchdog.log")).unwrap().contains("no answer within 10 s"));
}

/// A container that keeps restarting or has stopped does not show as unhealthy. When the desk is dead, this is the only place that can send alerts.
#[test]
fn a_container_that_keeps_dying_or_is_gone_is_told() {
    let w = world("gone");
    // Dies right after starting, over and over: starting again each time it is asked
    w.ps(&[("rustdesk", "restarting")]);
    w.tick(120.0); w.tick(120.0);
    assert!(w.said().is_empty(), "the few minutes a release takes to swap it");
    w.tick(120.0);
    let s = w.said();
    assert!(s.len() == 1 && s[0].0 == "emergency" && s[0].1.contains("autotrader-prod-rustdesk-1") && s[0].1.contains("restarting"), "{s:?}");
    for _ in 0..14 { w.tick(120.0); }
    assert!(w.said().is_empty(), "only once in 30 minutes");
    w.tick(120.0);
    assert_eq!(w.said().len(), 1);
    // Once well, counting starts over · after a sleep of the Mac too
    w.ps(&[]); w.tick(120.0);
    w.ps(&[("scheduler", "exited"), ("messenger", "")]); w.tick(120.0); w.tick(120.0); w.tick(400.0); w.tick(120.0);
    assert!(w.said().is_empty());
    w.tick(120.0);
    let s = w.said();
    assert!(s.len() == 2 && s[0].1.contains("scheduler-1 has not been running") && s[0].1.contains("exited") && s[1].1.contains("messenger-1 has not been running") && s[1].1.contains("none"), "{s:?}");
    // What was stopped by hand gives no alert
    w.put("paused", "");
    for _ in 0..20 { w.tick(120.0); }
    assert!(w.said().is_empty());
}

/// One that lives for about a minute is running each time it is asked → known from docker's own count.
#[test]
fn a_container_seen_running_but_restarted_three_times_is_told() {
    let w = world("flap");
    let n = "again.autotrader-prod-rustbot-1";
    w.put(n, "4");      // restarts from before are not counted
    w.tick(120.0);
    for k in ["5", "6"] { w.put(n, k); w.tick(120.0); }
    assert!(w.said().is_empty());
    w.put(n, "7"); w.tick(120.0);
    let s = w.said();
    assert!(s.len() == 1 && s[0].1.contains("rustbot-1 died and came back 3 times"), "{s:?}");
    w.tick(120.0);
    assert!(w.said().is_empty(), "the same is not said again and again");
    for k in ["8", "9"] { w.put(n, k); w.tick(120.0); }      // after the window (30 minutes) counting starts anew
    for _ in 0..16 { w.tick(120.0); }
    w.put(n, "10"); w.tick(120.0);
    w.put(n, "0"); w.tick(120.0);      // a container made anew
    w.put(n, "2"); w.tick(120.0);
    assert!(w.said().is_empty());
    w.put(n, "unknown"); w.tick(120.0);
    assert!(std::fs::read_to_string(w.d.join("watchdog.log")).unwrap().contains("could not read the restart count"));
}

/// A container that keeps dying gives only one alert per window (30 minutes), and another when it is still dying after it.
#[test]
fn a_container_that_keeps_flapping_is_told_once_per_window() {
    let w = world("flap_again");
    let n = "again.autotrader-prod-messenger-1";
    w.put(n, "0"); w.tick(120.0);
    let mut told = vec![];
    for k in 1..=22 { w.put(n, &(k * 2).to_string()); w.tick(120.0); if !w.said().is_empty() { told.push(k) } }      // 44 times in 44 minutes
    assert!(told.len() == 2 && told[0] == 2 && (told[1] - told[0]) * 120 >= 1800, "{told:?}");
}

#[test]
fn a_disk_running_out_is_told_every_six_hours() {
    let w = world("disk");
    w.put("gb", "10"); w.tick(120.0);
    assert!(w.said().is_empty());
    w.put("gb", "9"); w.tick(120.0);
    assert!(w.said()[0].1.contains("9.0GB"));
    w.tick(120.0);
    assert!(w.said().is_empty());
    w.tick(21_600.0);
    assert_eq!(w.said().len(), 1);
    // Measured even while docker is stopped (a full disk may be the reason)
    w.del("on"); w.put("dead", ""); w.tick(21_600.0);
    assert!(w.said().iter().any(|s| s.1.contains("free disk space of the Mac 9.0GB")));
    w.put("gb", "x"); w.tick(120.0);
}

/// An alert that did not go out has not been told — it goes at once when the way is open again.
#[test]
fn an_alert_that_failed_to_go_is_sent_again() {
    let w = world("mute");
    let n = "again.autotrader-prod-messenger-1";
    w.put("gb", "1"); w.put(n, "0"); w.mute.set(true);
    w.tick(120.0);
    w.put(n, "3"); w.tick(120.0);
    w.mute.set(false);
    w.tick(120.0);
    let s = w.said();
    assert!(s.len() == 2 && s.iter().any(|x| x.1.contains("came back 3 times")) && s.iter().any(|x| x.1.contains("disk")), "{s:?}");
    w.tick(120.0);
    assert!(w.said().is_empty());
    // the word that docker was revived too
    w.mute.set(true); w.del("on"); w.tick(120.0);
    w.mute.set(false); w.del("on"); w.tick(120.0);
    assert_eq!(w.said().len(), 1);
}

#[test]
fn a_clock_set_back_does_not_mute_the_alerts() {
    let w = world("clock_back");
    let n = "again.autotrader-prod-messenger-1";
    w.put("gb", "1"); w.put(n, "0"); w.tick(120.0);
    w.put(n, "3"); w.tick(120.0);
    assert_eq!(w.said().len(), 2);
    w.tick(-86_400.0);
    w.put(n, "6"); w.tick(120.0);
    assert_eq!(w.said().len(), 2, "one for the disk, one for dying again and again");
}
