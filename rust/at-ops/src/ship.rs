//! From a commit to paper trading, unattended: screen tests → gate → bar-close rehearsal → a quiet moment → release → status → screen check.
//! Every step runs as its own at-ops (heavy ones through the lock) and must end well before the next one starts. What was tested is what is released: when code changes in between, it stops (documents may).
use crate::{Res, run, stack::is_code};
use std::path::PathBuf;
use std::process::{Command, Stdio};

const MIN: i64 = 60;
/// Seconds until a deploy may start (Korean clock). Not around the full hour (bars close and are stored), not while the model ledgers judge (that covers the Korean open and the daily copy of the store as well), not around the Korean close with its collection.
pub fn quiet_s(now: f64) -> f64 {
    let day = (now as i64 + 9 * 3600).rem_euclid(86400) / MIN;
    let busy = |m: i64| {
        let (h, min) = (m / 60 % 24, m % 60);
        !(4..48).contains(&min) || (h % 4 == 1 && min < 35) || (15 * 60 + 20..17 * 60 + 35).contains(&(m % 1440))
    };
    let n = (0..1440).find(|n| !busy(day + n)).unwrap_or(0);      // some minute of a day is always free
    if n == 0 { 0.0 } else { (n * MIN) as f64 - now.rem_euclid(60.0) }
}

/// me = the at-ops to call · npx, now, sleep = tests put their own in.
pub struct Ship<'a> { pub root: PathBuf, pub me: String, pub npx: String, pub now: &'a dyn Fn() -> f64, pub sleep: &'a dyn Fn(f64) }
impl Ship<'_> {
    /// Runs one step with its output in results/gate/ship/<name>.log. Error = it did not end well (with the end of what it said).
    fn step(&self, name: &str, c: &mut Command, verdict: bool) -> Res<()> {
        let dir = self.root.join("results/gate/ship");
        let (log, t0) = (dir.join(format!("{name}.log")), std::time::Instant::now());
        let e = |x: std::io::Error| format!("{}: {x}", log.display());
        std::fs::create_dir_all(&dir).map_err(e)?;
        let f = std::fs::File::create(&log).map_err(e)?;
        let s = c.stdin(Stdio::null()).stdout(f.try_clone().map_err(e)?).stderr(f).status().map_err(|x| format!("{name}: {x}"))?;
        let text = String::from_utf8_lossy(&std::fs::read(&log).map_err(e)?).into_owned();
        let said = text.lines().rfind(|l| l.starts_with("verdict:")).unwrap_or("no verdict line");
        let ok = s.success() && (!verdict || said.starts_with("verdict: pass"));      // 0 without the verdict is no pass
        println!("{} {name} · {:.0} s · {} · {}", if ok { "✓" } else { "✗" }, t0.elapsed().as_secs_f64(), if verdict { said } else { "" }, log.display());
        if ok { return Ok(()) }
        let l: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        Err(format!("{name} ({s})\n    {}", l[l.len().saturating_sub(8)..].join("\n    ")))
    }
    fn git(&self, a: &[&str]) -> Res<String> { run(Command::new("git").args(a).current_dir(&self.root)) }
    /// clock = the situations to rehearse (empty = none).
    pub fn go(&self, svcs: &[String], clock: &[String]) -> Res<Vec<String>> {
        crate::stack::plan(svcs)?;      // a mistyped service is told now, not after half an hour
        let sha = self.git(&["rev-parse", "HEAD"])?.trim().to_string();
        let still = |when: &str| -> Res<()> {
            if crate::stopped() { return Err(format!("stop signal {when} — nothing was released")) }
            let dirty: Vec<String> = self.git(&["status", "--porcelain", "--no-renames"])?.lines().filter(|l| l.get(3..).is_none_or(is_code)).map(String::from).collect();
            if !dirty.is_empty() { return Err(format!("{when} there are changes that are not committed:\n{}", dirty.join("\n"))) }
            let moved: Vec<String> = self.git(&["diff", "--name-only", "--no-renames", &sha, "HEAD"])?.lines().filter(|p| is_code(p)).map(String::from).collect();
            if !moved.is_empty() { return Err(format!("{when} HEAD is no longer {} — what was tested is not what would be released:\n{}", &sha[..8], moved.join("\n"))) }
            Ok(())
        };
        still("before the start")?;
        let web = self.root.join("webapp");
        let own = |a: &[&str]| { let mut c = Command::new(&self.me); c.args(a).current_dir(&self.root); c };
        let me = self.me.as_str();
        self.step("types", Command::new(&self.npx).args(["tsc", "--noEmit"]).current_dir(&web), false)?;
        self.step("screens", Command::new(&self.npx).args(["vitest", "run"]).current_dir(&web), false)?;
        self.step("gate", &mut own(&["lock", "--first", me, "gate"]), true)?;
        if !clock.is_empty() {
            let mut a = vec!["lock", "--first", me, "clock"];
            a.extend(clock.iter().map(String::as_str));
            self.step("clock", &mut own(&a), true)?;
        }
        loop {
            let s = quiet_s((self.now)());
            if s <= 0.0 || crate::stopped() { break }
            println!("waiting {:.0} minutes for a quiet moment", (s / 60.0).ceil());
            (self.sleep)(s);
        }
        still("before the release")?;
        let mut a = vec!["lock", "--first", me, "release"];
        a.extend(svcs.iter().map(String::as_str));
        self.step("release", &mut own(&a), true)?;
        // it runs now: both looks are taken, whatever the first one says
        Ok([self.step("status", &mut own(&["status"]), true), self.step("look", &mut own(&["screen", "--secs", "40"]), true)].into_iter().filter_map(Result::err).collect())
    }
}
