//! After a push: did everything arrive, and did GitHub's tests of exactly that commit pass. It pushes nothing: that stays a command of its own, for which the user is asked.
use crate::{run, Res};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

pub const EVERY_S: f64 = 30.0;
const NONE_YET: usize = 10;      // five minutes until GitHub shows a run
const LIMIT: usize = 120;        // one hour
const SILENT: usize = 5;

/// The runs of one commit. None = not over (or none there yet), else what failed.
pub fn over(runs: &Value) -> Res<Option<Vec<String>>> {
    let l = runs.as_array().ok_or("gh: odd answer")?;
    if l.is_empty() { return Ok(None) }
    let text = |r: &Value, k: &str| r[k].as_str().map(String::from).ok_or_else(|| format!("gh: a run without {k}"));
    let mut bad = vec![];
    for r in l {
        if text(r, "status")? != "completed" { return Ok(None) }
        let c = text(r, "conclusion")?;
        if c != "success" { bad.push(format!("{}: {c} — {}", text(r, "name")?, text(r, "url")?)) }
    }
    Ok(Some(bad))
}

pub fn go(root: &Path, gh: &str, sleep: &dyn Fn(f64)) -> Res<Vec<String>> {
    let git = |a: &[&str]| run(Command::new("git").args(a).current_dir(root)).map(|s| s.trim().to_string());
    git(&["fetch", "-q", "origin", "main"])?;
    let (here, there) = (git(&["rev-parse", "main"])?, git(&["rev-parse", "origin/main"])?);
    if here != there {
        let n = |r: &str| git(&["rev-list", "--count", r]);
        return Ok(vec![format!("main and origin/main differ: {} commits not pushed, {} not fetched", n("origin/main..main")?, n("main..origin/main")?)]);
    }
    println!("{} is pushed: {}", &here[..8.min(here.len())], git(&["log", "-1", "--format=%s", "main"])?);
    let (mut empty, mut silent) = (0, 0);
    for i in 0..LIMIT {
        if crate::stopped() { return Err("stopped".into()) }
        let got = run(Command::new(gh).args(["run", "list", "--commit", &here, "--json", "name,status,conclusion,url"]).current_dir(root)).and_then(|s| serde_json::from_str::<Value>(&s).map_err(|e| format!("gh: {e}")));
        match got {
            Err(e) => { silent += 1; if silent >= SILENT { return Err(e) } }
            Ok(v) => {
                silent = 0;
                if let Some(bad) = over(&v)? { return Ok(bad) }
                if v.as_array().is_some_and(Vec::is_empty) { empty += 1; if empty >= NONE_YET { return Err("GitHub shows no run for this commit".into()) } }
            }
        }
        if i % 10 == 9 { eprintln!("[ci] {:.0} min", (i + 1) as f64 * EVERY_S / 60.0) }
        sleep(EVERY_S);
    }
    Err("GitHub's tests are not over after an hour".into())
}
