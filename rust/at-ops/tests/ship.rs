//! `at-ops ship`: a fake at-ops and a fake npx write down what they are asked.
use at_ops::ship::{quiet_s, Ship};
use std::cell::Cell;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

/// 2026-12-31 h:m Korean time
fn kst(h: i64, m: i64) -> f64 { (1_798_642_800 + h * 3600 + m * 60) as f64 }

#[test]
fn a_deploy_waits_for_a_quiet_moment() {
    assert_eq!(kst(0, 0) as i64 % 86400, 54000);      // midnight in Korea is 15:00 UTC
    for (at, want) in [((10, 4), 0), ((10, 47), 0), ((10, 48), 16), ((11, 0), 4), ((8, 47), 0), ((8, 50), 45), ((9, 4), 31), ((9, 34), 1), ((9, 35), 0), ((13, 10), 25), ((14, 10), 0), ((15, 19), 0), ((15, 20), 135), ((17, 34), 1), ((17, 35), 0), ((23, 50), 14), ((0, 50), 45), ((1, 20), 15)] {
        assert_eq!(quiet_s(kst(at.0, at.1)), (want * 60) as f64, "{at:?}");
    }
    assert_eq!(quiet_s(kst(10, 48) + 20.0), 16.0 * 60.0 - 20.0);
}

struct World { root: PathBuf, now: Cell<f64> }
impl World {
    fn new(name: &str, at: f64) -> World {
        let d = std::env::temp_dir().join(format!("at_ops_ship_{name}_{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let root = d.join("repo");
        std::fs::create_dir_all(root.join("webapp")).unwrap();
        std::fs::write(root.join("webapp/x"), "").unwrap();
        std::fs::write(root.join(".gitignore"), "results/\n").unwrap();
        for f in ["ops", "npx"] {
            let p = d.join(f);
            std::fs::write(&p, format!(r#"#!/bin/bash
D=$(dirname "$0"); echo "{f} $*" >> $D/calls
for w in "$@"; do last=$w; [ -e "$D/do.$w" ] && . "$D/do.$w"; done
echo "verdict: pass"
"#)).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let w = World { root, now: Cell::new(at) };
        w.sh("git init -q && git add -A && git -c user.name=t -c user.email=t@t commit -qm x");
        w
    }
    fn dir(&self) -> PathBuf { self.root.parent().unwrap().into() }
    fn sh(&self, c: &str) { assert!(Command::new("bash").args(["-c", c]).current_dir(&self.root).status().unwrap().success(), "{c}") }
    fn when(&self, word: &str, run: &str) { std::fs::write(self.dir().join(format!("do.{word}")), run).unwrap() }
    fn go(&self, svcs: &[&str], clock: &[&str]) -> Result<Vec<String>, String> {
        let s = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let exe = |n: &str| self.dir().join(n).to_string_lossy().into_owned();
        Ship { root: self.root.clone(), me: exe("ops"), npx: exe("npx"), now: &|| self.now.get(), sleep: &|x| self.now.set(self.now.get() + x) }.go(&s(svcs), &s(clock))
    }
    fn calls(&self) -> Vec<String> { std::fs::read_to_string(self.dir().join("calls")).unwrap_or_default().replace(&format!("{} ", self.dir().join("ops").display()), "").lines().map(String::from).collect() }
}
impl Drop for World { fn drop(&mut self) { std::fs::remove_dir_all(self.dir()).unwrap() } }

#[test]
fn the_steps_go_in_order_and_the_release_waits() {
    let w = World::new("order", kst(10, 50));
    assert_eq!(w.go(&["all"], &["daily", "stocks"]), Ok(vec![]));
    assert_eq!(w.calls(), ["npx tsc --noEmit", "npx vitest run", "ops lock --first gate", "ops lock --first clock daily stocks", "ops lock --first release all", "ops status", "ops screen --secs 40"]);
    assert_eq!(w.now.get(), kst(11, 4));
    assert!(std::fs::read_to_string(w.root.join("results/gate/ship/gate.log")).unwrap().contains("verdict: pass"));
    std::fs::remove_file(w.dir().join("calls")).unwrap();
    assert_eq!(w.go(&["dashboard"], &[]), Ok(vec![]));
    assert!(!w.calls().iter().any(|c| c.contains("clock")) && w.calls().contains(&"ops lock --first release dashboard".to_string()));
}

#[test]
fn nothing_is_released_after_a_step_that_did_not_end_well() {
    for (word, run, says) in [("tsc", "echo 'x.ts: wrong type'; exit 2", "wrong type"), ("vitest", "exit 1", "screens"), ("gate", "echo 'verdict: fail 2'; exit 1", "verdict: fail 2"), ("gate", "exit 0", "gate"), ("gate", "echo 'verdict: fail 2'; exit 0", "verdict: fail 2"), ("clock", "echo 'verdict: fail late'; exit 1", "late"),
        ("clock", "echo y >> webapp/x", "not committed"), ("clock", "echo y >> webapp/x; git -c user.name=t -c user.email=t@t commit -qam y", "no longer")] {
        let w = World::new("stop", kst(10, 10));
        w.when(word, run);
        let e = w.go(&["all"], &["daily"]).unwrap_err();
        assert!(e.contains(says) && !w.calls().iter().any(|c| c.contains("release")), "{word} {run}: {e} {:?}", w.calls());
    }
    let w = World::new("typo", kst(10, 10));
    assert!(w.go(&["dashbord"], &[]).is_err() && w.calls().is_empty());
    std::fs::write(w.root.join("new"), "").unwrap();
    assert!(w.go(&["all"], &[]).unwrap_err().contains("not committed") && w.calls().is_empty());
}

/// A line in the queue, committed or not, does not cost a deploy its three quarters of an hour. Code hidden behind a document does.
#[test]
fn documents_may_change_on_the_way() {
    let commit = "git add -A; git -c user.name=t -c user.email=t@t commit -qm y";
    for (run, ok) in [("mkdir docs; echo y > docs/a.md".to_string(), true), (format!("echo y > RESTART_PROTOCOL.md; {commit}"), true), (format!("mkdir docs; echo y > docs/a.md; echo y >> webapp/x; {commit}"), false),
        (format!("mkdir docs; git mv webapp/x docs/x; {commit}"), false), ("mkdir docs; git mv webapp/x docs/x".into(), false)] {
        let w = World::new("docs", kst(10, 10));
        w.when("clock", &run);
        assert_eq!(w.go(&["all"], &["daily"]).is_ok(), ok, "{run}");
        assert_eq!(w.calls().iter().any(|c| c.contains("release")), ok, "{run}");
    }
}

/// After the release both looks are taken and both troubles are told. A release that failed is not looked at.
#[test]
fn trouble_after_the_release_is_told() {
    let w = World::new("after", kst(10, 10));
    w.when("status", "echo 'verdict: fail 1 red'; exit 1");
    w.when("screen", "echo 'verdict: fail unknown quiet'; exit 1");
    let bad = w.go(&["all"], &[]).unwrap();
    assert!(bad.len() == 2 && bad[0].contains("1 red") && bad[1].contains("quiet"), "{bad:?}");
    w.when("release", "echo 'verdict: fail build'; exit 1");
    std::fs::remove_file(w.dir().join("calls")).unwrap();
    assert!(w.go(&["all"], &[]).unwrap_err().contains("fail build") && !w.calls().contains(&"ops status".to_string()));
}
