//! Around a push: the secret check that may stop it, and what GitHub says afterwards. In temporary repositories, with a fake gh.
use at_ops::ci::{go, over};
use serde_json::json;
use std::cell::Cell;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn sh(d: &Path, cmd: &str) -> (i32, String) {
    let o = Command::new("bash").arg("-c").arg(cmd).current_dir(d).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned())
}
fn ok(d: &Path, cmd: &str) -> String { let (c, s) = sh(d, cmd); assert_eq!(c, 0, "{cmd}: {s}"); s }
/// main with one commit that is on origin.
fn repo(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("at_ops_push_{name}_{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    ok(&d, "git init -q --bare o.git && git init -q -b main r && cd r && git config user.name t && git config user.email t@t && git remote add origin ../o.git && echo 1 > a && git add a && git commit -qm one && git push -q origin main && git fetch -q origin");
    d.join("r")
}

#[test]
fn the_secret_check_stops_what_it_could_not_read() {
    let r = repo("hook");
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/install_git_hooks.sh");
    ok(&r, &format!("sh {}", script.display()));
    let secret = format!("ghp{}{}", "_", "a1B2".repeat(7));      // in two parts: this file is scanned too
    let push = "echo \"x $(git rev-parse HEAD) x 0\" | sh .git/hooks/pre-push";
    assert_eq!(sh(&r, push).0, 0);
    std::fs::write(r.join("한글 이름.txt"), "fine").unwrap();
    assert_eq!(sh(&r, push), (0, String::new()));
    std::fs::write(r.join("new.txt"), &secret).unwrap();
    let (c, s) = sh(&r, push);
    assert!(c == 1 && s.contains("hits=1") && !s.contains(&secret), "{s}");
    ok(&r, "git add new.txt && git commit -qm two && git rm -q new.txt && git commit -qm three");      // taken out again, still in the history
    assert!(sh(&r, push).1.contains("hits=2"), "{}", sh(&r, push).1);
    ok(&r, "git reset -q --hard origin/main");
    let (c, s) = sh(&r, "echo \"x deadbeefdeadbeefdeadbeefdeadbeefdeadbeef x 0\" | sh .git/hooks/pre-push");
    assert!(c == 1 && s.contains("could not be read"), "{s}");
    std::fs::write(r.join("shut"), "x").unwrap();
    std::fs::set_permissions(r.join("shut"), std::fs::Permissions::from_mode(0)).unwrap();
    let (c, s) = sh(&r, push);
    assert!(c == 1 && s.contains("shut could not be read"), "{s}");
}

#[test]
fn a_run_is_over_only_when_all_are() {
    let r = |s: &str, c: &str| json!({"name": "CI", "status": s, "conclusion": c, "url": "u"});
    assert_eq!(over(&json!([])).unwrap(), None);
    assert_eq!(over(&json!([r("completed", "success"), r("in_progress", "")])).unwrap(), None);
    assert_eq!(over(&json!([r("completed", "success")])).unwrap(), Some(vec![]));
    for c in ["failure", "cancelled", "timed_out"] { assert_eq!(over(&json!([r("completed", "success"), r("completed", c)])).unwrap().unwrap().len(), 1, "{c}") }
    assert!(over(&json!({"message": "Not Found"})).is_err() && over(&json!([{"status": "completed"}])).is_err());
}

#[test]
fn after_a_push_the_tests_of_that_commit_are_waited_for() {
    let r = repo("ci");
    let gh = r.join("../gh");
    let answers = |s: &str| { std::fs::write(&gh, format!("#!/bin/bash\necho \"$*\" >> \"$0.calls\"; n=$(($(wc -l < \"$0.calls\"))); {s}\n")).unwrap(); std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap(); std::fs::remove_file(r.join("../gh.calls")).ok(); };
    let naps = Cell::new(0);
    let ask = || { naps.set(0); go(&r, gh.to_str().unwrap(), &|_| naps.set(naps.get() + 1)) };
    let run = |s: &str, c: &str| format!(r#"echo '[{{"name":"CI","status":"{s}","conclusion":"{c}","url":"u"}}]'"#);
    answers(&format!("case $n in 1) echo '[]';; 2) exit 1;; 3) {};; *) {};; esac", run("in_progress", ""), run("completed", "success")));
    assert_eq!((ask().unwrap(), naps.get()), (vec![], 3));
    let head = ok(&r, "git rev-parse HEAD");
    assert!(std::fs::read_to_string(r.join("../gh.calls")).unwrap().contains(head.trim()));
    answers(&run("completed", "failure"));
    assert!(ask().unwrap()[0].contains("CI: failure"));
    answers("echo '[]'");
    assert!(ask().unwrap_err().contains("no run"));
    answers("exit 1");
    assert!(ask().is_err() && naps.get() < 10);
    ok(&r, "git commit -q --allow-empty -m two");
    answers(&run("completed", "success"));
    assert!(ask().unwrap()[0].contains("1 commits not pushed"));
}
