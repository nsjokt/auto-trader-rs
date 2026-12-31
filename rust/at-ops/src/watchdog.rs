//! The Mac's watchdog — launchd calls it once every 2 minutes. It runs on the Mac, because inside a container it would die together with docker.
//!   docker (OrbStack) stopped → `orbctl start` (a silent stop seen 12 times: the bot stood still for 39 minutes without an alert)
//!   a container unhealthy for about 20 minutes → restarted
//!   a container not running · one that dies over and over · too little disk → an alert only (fixing it is a person's job)
//! Nothing under the desktop (repository, ledger backups, .env) is opened: a program started by launchd hangs without end waiting for the permission answer, and while one run has not ended launchd does not start the next, so the whole watch dies (12-26). The scheduler and the screen look after backups.
//! With `~/.at_orbstack_paused` there, someone is working on it by hand and nothing is revived.
use crate::{replace, stack, Res};
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

const TICKS: u64 = 10;              // unhealthy this many times in a row (about 20 minutes awake) — it does not act on the stale state right after the Mac wakes
const GAP_S: f64 = 300.0;           // looks further apart than this (the Mac slept) are not in a row
const WINDOW_S: f64 = 1800.0;       // time between equal alerts · the window in which repeated stops are counted
const FLAPS: usize = 3;
const GONE: u64 = 3;                // an alert after not running this many times in a row (about 6 minutes) — the seconds of a deploy and the 90 s of the takeover drill pass
const DISK_S: f64 = 21_600.0;       // time between disk alerts
/// The end of one run (seconds) — longer than the longest way when it cannot be revived (asking 10 + 4 + 10, starting 60, waiting 57, looking again 16 = 157 s) plus sending the alert.
pub const LIMIT_S: u64 = 240;

/// dir = folder of state and log (off the desktop). tell = (level, text).
pub struct Dog<'a> { pub docker: String, pub orbctl: String, pub df: String, pub dir: PathBuf, pub pause: PathBuf, pub now: &'a dyn Fn() -> f64, pub sleep: &'a dyn Fn(f64), pub tell: &'a dyn Fn(&str, &str) -> Res<()> }

impl Dog<'_> {
    pub fn log(&self, msg: &str) {
        let at = at_runtime::replay::iso_naive((((self.now)() + 9.0 * 3600.0) * 1e6) as i64);
        let (line, f) = (format!("{} {msg}", &at[..19]), self.dir.join("watchdog.log"));
        println!("{line}");
        if std::fs::metadata(&f).is_ok_and(|m| m.len() > 1_000_000) { if let Err(e) = std::fs::rename(&f, self.dir.join("watchdog.log.1")) { println!("could not roll the record over: {e}") } }
        if let Err(e) = std::fs::File::options().append(true).create(true).open(&f).and_then(|mut f| writeln!(f, "{line}")) { println!("record {}: {e}", f.display()) }      // what goes to the screen is kept by launchd separately
    }
    /// Did it go out? An alert that did not is kept in the log, and the caller does not write 'told' (the next run sends it again).
    fn say(&self, level: &str, msg: &str) -> bool {
        self.log(&format!("[{level}] {msg}"));
        (self.tell)(level, msg).map_err(|e| self.log(&format!("could not leave the alert: {e}"))).is_ok()
    }
    /// Does docker answer? A stopped docker hangs without an answer, so it waits only 10 s.
    fn up(&self) -> bool { within(Command::new(&self.docker).args(["version", "--format", "{{.Server.Version}}"]), 10).is_ok() }
    /// Starts it and looks whether it is still alive a moment later. `orbctl stop` is never called: a start in progress was once taken for a fault and a healthy one was switched off over and over (07-14).
    fn start(&self) -> &'static str {
        if let Err(e) = within(Command::new(&self.orbctl).arg("start"), 60) { self.log(&e) }
        let until = (self.now)() + 45.0;
        while !self.up() { if (self.now)() > until { return "down" } (self.sleep)(2.0) }
        (self.sleep)(6.0);
        if self.up() { "stable" } else { "unstable" }
    }
    fn revive(&self, st: &mut Value, now: f64) -> i32 {
        self.log("Docker is down for certain — orbctl start");
        let r = self.start();
        let mut l: Vec<f64> = st["restart_history"].as_array().into_iter().flatten().filter_map(Value::as_f64).filter(|t| now - t <= WINDOW_S).collect();
        l.push(now);
        let (key, level, msg) = match r {
            "down" => ("restart_fail", "emergency", "Docker (OrbStack) is down and `orbctl start` does not bring it back — all paper trading is stopped. By hand: `orbctl stop && orbctl start`, then `docker ps`.".to_string()),
            "unstable" => ("restart_unstable", "emergency", "Docker (OrbStack) came up and died again at once — check the free disk space and the images.".into()),
            _ if l.len() >= FLAPS => ("restart_flapping", "emergency", format!("Docker (OrbStack) stopped {} times in 30 minutes and was started again — look for the cause (disk, sleep).", l.len())),
            _ => ("restart_ok", "warning", "Docker (OrbStack) was down and was started again — the containers come back by themselves.".into()),
        };
        st["restart_history"] = json!(l);
        if st["last_key"] != key || !recent(&st["last_alert_ts"], now, WINDOW_S) { if self.say(level, &msg) { st["last_key"] = json!(key); st["last_alert_ts"] = json!(now) } } else { self.log(&msg) }
        (r != "stable") as i32
    }
    fn unhealthy(&self) -> Res<String> { within(Command::new(&self.docker).args(["ps", "--filter", "health=unhealthy", "--format", "{{.Names}}"]), 10) }
    /// Restarts containers that are unhealthy several times in a row. Only those with a health check (desk, quotes, screen) — trading is covered by rustguard and the desk sends the alert.
    fn sick(&self, st: &mut Value, now: f64) -> Res<()> {
        let s = self.unhealthy()?;
        let fresh = now - st["wedge_ts"].as_f64().unwrap_or(0.0) <= GAP_S;
        let mut next = json!({});
        for n in s.lines().filter(|n| stack::SERVICES.iter().any(|x| stack::container(x) == *n)) {
            let k = if fresh { st["wedge"][n].as_u64().unwrap_or(0) } else { 0 } + 1;
            self.log(&format!("{n} unhealthy {k}/{TICKS}"));
            if k < TICKS { next[n] = json!(k); continue }
            match within(Command::new(&self.docker).args(["restart", n]), 60) { Ok(_) => self.say("warning", &format!("{n} was unhealthy for more than 20 minutes → restarted.")), Err(e) => self.say("emergency", &format!("{n} is unhealthy for more than 20 minutes and could not be restarted — check by hand: {e}")) };
        }
        (st["wedge"], st["wedge_ts"]) = (next, json!(now));
        Ok(())
    }
    /// Those not running and those that die over and over. unhealthy does not show them — at each start the health goes back to starting, and a stopped one has none.
    fn gone(&self, st: &mut Value, now: f64) -> Res<()> {
        let have = within(Command::new(&self.docker).args(["ps", "-a", "--format", "{{.Names}} {{.State}}"]), 10)?;
        let fresh = now - st["gone_ts"].as_f64().unwrap_or(0.0) <= GAP_S;
        let mut next = json!({});
        for n in stack::SERVICES.map(stack::container) {
            let old = &st["gone"][&n];
            let state = have.lines().find_map(|l| l.split_once(' ').filter(|x| x.0 == n).map(|x| x.1.trim())).unwrap_or("none");
            let k = if state == "running" { 0 } else if fresh { old["n"].as_u64().unwrap_or(0) + 1 } else { 1 };
            // how often Docker brought it back — when the window is over or it was made anew (fewer), counting starts again from there
            let died = if state == "none" { 0 } else { let s = within(Command::new(&self.docker).args(["inspect", "-f", "{{.RestartCount}}", &n]), 10)?; s.trim().parse::<u64>().map_err(|_| format!("{n}: could not read the restart count {s:?}"))? };
            let (mut from, mut at) = (old["from"].as_u64().unwrap_or(died), old["at"].as_f64().unwrap_or(now));
            if died < from || !(0.0..=WINDOW_S).contains(&(now - at)) { (from, at) = (died, now) }
            let mut told = old["told"].as_f64().filter(|_| recent(&old["told"], now, WINDOW_S));      // already told in this window
            if told.is_none() && died - from >= FLAPS as u64 { if self.say("emergency", &format!("{n} died and came back {} times within 30 minutes — the last lines of `docker logs {n}` say why.", died - from)) { (from, at, told) = (died, now, Some(now)) } }
            else if k % (WINDOW_S as u64 / 120) == GONE { self.say("emergency", &format!("{n} has not been running for more than {} minutes ({state}) — check by hand. If it was stopped on purpose: `touch ~/.at_orbstack_paused`.", (k - 1) * 2)); }
            next[&n] = json!({"n": k, "from": from, "at": at, "told": told});
        }
        (st["gone"], st["gone_ts"]) = (next, json!(now));
        Ok(())
    }
    /// The Mac's disk — when full, docker stops and the ledger cannot be written either.
    fn disk(&self, st: &mut Value, now: f64) -> Res<()> {
        let gb = stack::free_gb(&within(Command::new(&self.df).args(["-k", "/"]), 10)?)?;
        if gb < stack::DISK_GB && !recent(&st["disk_ts"], now, DISK_S) && self.say("emergency", &format!("free disk space of the Mac {gb:.1}GB — below {:.0}GB Docker may stop. Empty rust/target of finished working folders first.", stack::DISK_GB)) { st["disk_ts"] = json!(now) }
        Ok(())
    }
    /// Only looks.
    pub fn look(&self) -> String {
        let sick = self.unhealthy().map_or_else(|e| e, |s| if s.trim().is_empty() { "none".into() } else { s.trim().replace('\n', ", ") });
        format!("Docker {} · marked as stopped by hand {} · unhealthy {sick}", if self.up() { "ok" } else { "no answer" }, if self.pause.exists() { "yes" } else { "none" })
    }
    /// Once. Returns = exit code (1 = docker could not be revived).
    pub fn tick(&self) -> i32 {
        if let Err(e) = std::fs::create_dir_all(&self.dir) { println!("{}: {e}", self.dir.display()) }      // docker is revived even when no log can be written
        let (file, now) = (self.dir.join("state.json"), (self.now)());
        let mut st = match std::fs::read_to_string(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
            r => r.map_err(|e| e.to_string()).and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string())).and_then(|v: Value| if v.is_object() { Ok(v) } else { Err("odd shape".into()) })
                .unwrap_or_else(|e| { self.log(&format!("could not read the last state, counting from the start: {e}")); json!({}) }),
        };
        let paused = self.pause.exists();
        let mut rc = 0;
        if self.up() {
            if st["down"] == true { self.log("Docker is ok"); st["down"] = json!(false) }
            if !paused { for r in [self.sick(&mut st, now), self.gone(&mut st, now)] { if let Err(e) = r { self.log(&e) } } }
        } else if paused {
            self.log("Docker is down — it is marked as stopped by hand (~/.at_orbstack_paused), left as it is");
            st["down"] = json!(true);
        } else {
            (self.sleep)(4.0);      // may be a moment in which the Mac has just woken or the disk is busy
            if self.up() { self.log("Docker gave no answer for a moment — left as it is") } else { st["down"] = json!(true); rc = self.revive(&mut st, now) }
        }
        if let Err(e) = self.disk(&mut st, now) { self.log(&format!("could not measure the disk: {e}")) }
        if let Err(e) = replace(&file, &st.to_string()) { self.log(&format!("could not write the state: {e}")) }
        rc
    }
}

/// Have fewer than span seconds passed since the time written down? A time in the future (the clock was set back) counts as none — so that alerts are not blocked meanwhile.
fn recent(at: &Value, now: f64, span: f64) -> bool { at.as_f64().is_some_and(|t| (0.0..span).contains(&(now - t))) }

/// Killed when it does not end in time — a program that asked a stopped docker does not end by itself. Only for output that fits one pipe (64 KB).
fn within(c: &mut Command, secs: u64) -> Res<String> {
    use std::process::Stdio;
    let what = c.get_program().to_string_lossy().into_owned();
    let e = |x: std::io::Error| format!("{what}: {x}");
    let mut p = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(e)?;
    let t = Instant::now();
    while p.try_wait().map_err(e)?.is_none() {
        if t.elapsed() >= Duration::from_secs(secs) {
            p.kill().map_err(e)?;
            p.wait().map_err(e)?;
            return Err(format!("{what}: no answer within {secs} s"));
        }
        std::thread::sleep(Duration::from_millis(10));      // several things are asked in one go, so this pause adds up as it is
    }
    let o = p.wait_with_output().map_err(e)?;
    if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).into_owned()) } else { Err(format!("{what} failed ({}): {}", o.status, String::from_utf8_lossy(&o.stderr).trim())) }
}
/// Sets the end of this program: whatever hangs, after limit it calls on_time_out and ends with exit code 1 — only then does launchd start the next one.
pub fn end_by(limit: Duration, on_time_out: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        std::thread::spawn(on_time_out);      // the log can hang for the same reason → on its own thread, and waited for only a moment
        std::thread::sleep(Duration::from_secs(3));
        std::process::exit(1)
    });
}
