//! Making and removing working folders: with something to lose nothing is deleted, and the real data behind the links stays as it is.
//! Runs in CI too — data/snapshots is a fake one made in a temp repository (.github/ci-rust.sh).
use at_ops::tree::{add, list, rm};
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(d: &Path, a: &[&str]) { assert!(Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(a).current_dir(d).output().unwrap().status.success(), "{a:?}") }
fn put(p: PathBuf, s: &str) { std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, s).unwrap() }

#[test]
fn a_tree_goes_only_when_nothing_is_lost() {
    let d = std::env::temp_dir().join(format!("at_ops_tree_{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    let (r, a, b) = (d.join("main"), d.join("wt-a"), d.join("wt-b"));
    put(r.join("x.txt"), "1"); put(r.join(".gitignore"), "data/\ntarget/\nwebapp/node_modules\n*.log\nresults/\n"); put(r.join("data/snapshots/s.bin"), "quotes"); put(r.join("webapp/node_modules/v.js"), "v");
    git(&r, &["init", "-q", "-b", "main"]); git(&r, &["add", "."]); git(&r, &["commit", "-qm", "1"]);
    let s = |p: &Path| p.to_str().unwrap().to_string();
    add(&r, &a, None).unwrap(); add(&r, &b, Some("HEAD")).unwrap();
    assert_eq!(std::fs::read_to_string(a.join("data/snapshots/s.bin")).unwrap(), "quotes");
    assert!(add(&r, &a, None).is_err());
    put(a.join("rust/target/o"), "can be made again");
    assert_eq!(list(&r).unwrap().matches("may be removed").count(), 2, "{}", list(&r).unwrap());
    // Uncommitted files · results git does not look at · commits missing in main → refused, and a sound folder given along with them stays too
    for (f, why) in [("new.txt", "new.txt"), ("run.log", "run.log"), ("data/own.bin", "data/own.bin"), ("results/dist/t.json", "t.json"), ("reports/target/s.json", "s.json")] {
        put(a.join(f), "x");
        let e = rm(&r, &[s(&b), s(&a)]).unwrap_err();
        assert!(e.contains(why) && b.exists() && a.join(f).exists() && a.join("data/snapshots").is_symlink(), "{f}: {e}");
        std::fs::remove_file(a.join(f)).unwrap();
    }
    // Changes of tracked files — even with a mark that hides them
    for hide in [None, Some("assume-unchanged"), Some("skip-worktree")] {
        if let Some(h) = hide { git(&a, &["update-index", &format!("--{h}"), "x.txt"]) }
        put(a.join("x.txt"), "being edited");
        let e = rm(&r, &[s(&b), s(&a)]).unwrap_err();
        assert!(e.contains("x.txt") && b.exists() && a.join("data/snapshots").is_symlink(), "{hide:?}: {e}");
        if let Some(h) = hide { git(&a, &["update-index", &format!("--no-{h}"), "x.txt"]) }
        git(&a, &["checkout", "-q", "x.txt"]);
    }
    // A locked folder · a program running inside it
    git(&r, &["worktree", "lock", &s(&a)]);
    assert!(rm(&r, &[s(&b), s(&a)]).unwrap_err().contains("locked") && b.exists() && a.join("data/snapshots").is_symlink());
    git(&r, &["worktree", "unlock", &s(&a)]);
    let mut job = Command::new("sleep").arg("60").current_dir(a.join("rust")).spawn().unwrap();
    let e = rm(&r, &[s(&b), s(&a)]).unwrap_err();
    job.kill().unwrap(); job.wait().unwrap();
    assert!(e.contains(&job.id().to_string()) && b.exists() && a.exists(), "{e}");
    put(a.join("x.txt"), "2"); git(&a, &["commit", "-qam", "2"]);
    assert!(rm(&r, &[s(&a)]).unwrap_err().contains("not in main: 1") && list(&r).unwrap().contains("not in main: 1"));
    git(&r, &["merge", "-q", "--ff-only", "wt-a"]);
    assert!(rm(&r, &[s(&r)]).is_err() && rm(&r, &[]).is_err());
    git(&r, &["checkout", "-q", "-b", "other", "HEAD~1"]);      // even when the main folder is on another branch
    rm(&r, &[s(&a), s(&b)]).unwrap();
    assert!(!a.exists() && !b.exists() && list(&r).unwrap().is_empty());
    assert_eq!((std::fs::read_to_string(r.join("data/snapshots/s.bin")).unwrap().as_str(), r.join("webapp/node_modules/v.js").exists()), ("quotes", true));
    assert!(Command::new("git").args(["rev-parse", "-q", "--verify", "wt-a"]).current_dir(&r).output().unwrap().stdout.is_empty(), "the branch is removed too");
    std::fs::remove_dir_all(&d).ok();
}
