//! Test tools: the queue that runs one thing at a time (lock) · the mutation check (mutate) · the gate before a deploy (gate) · comparing trade by trade (trades).
use crate::{cargo, ls, replace, stack, stopped, Res};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// ── lock ──
/// One for this Mac, not one per working folder.
pub fn lock_file() -> Res<PathBuf> { Ok(PathBuf::from(std::env::var("HOME").map_err(|_| "no HOME — where the lock file is, is unknown")?).join(".cache/auto_trader_ops.lock")) }
/// Is work that goes first waiting? No file, or its owner is dead = no.
fn waiting(first: &Path) -> bool {
    let Some(pid) = std::fs::read_to_string(first).ok().and_then(|s| s.trim().parse::<u32>().ok()) else { return false };
    Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}
/// Waits its turn and takes the lock — freed when the returned file is dropped. first = the deploy: other work steps aside while it waits. calm = once after taking it (keeping clear of a bar close).
fn turn(lock: &Path, first: bool, calm: impl Fn()) -> Res<File> {
    let e = |x: std::io::Error| format!("{}: {x}", lock.display());
    std::fs::create_dir_all(lock.parent().unwrap_or(Path::new("."))).map_err(e)?;
    let (mark, t0) = (lock.with_extension("first"), Instant::now());
    if first { std::fs::write(&mark, std::process::id().to_string()).map_err(e)? }      // shortcut: remembers only one that goes first, make it a list when two must queue at once
    let f = File::options().append(true).create(true).open(lock).map_err(e)?;
    loop {
        f.lock().map_err(e)?;
        if first || !waiting(&mark) { break }
        f.unlock().map_err(e)?;
        std::thread::sleep(Duration::from_secs(5));
    }
    if first { std::fs::remove_file(&mark).ok(); }      // if it stays, nobody steps aside for a dead owner (waiting)
    calm();
    eprintln!("[lock] waited {:.0} s", t0.elapsed().as_secs_f64());
    Ok(f)
}
/// The mark left for a command that runs with the lock held — taking it again inside would wait forever.
pub const HELD: &str = "AT_OPS_LOCK";
/// Waits its turn, runs the command at low priority and returns its exit code.
pub fn lock(lock: &Path, first: bool, cmd: &[String], calm: impl Fn()) -> Res<i32> {
    if cmd.is_empty() { return Err("a command to run is needed".into()) }
    let _turn = turn(lock, first, calm)?;
    let s = Command::new("nice").args(["-n", "15"]).args(cmd).env("PATH", crate::path_with_cargo()).env("CARGO_BUILD_JOBS", "3").env(HELD, "1").status().map_err(|x| format!("{}: {x}", cmd[0]))?;
    Ok(s.code().unwrap_or(1))      // killed by a signal = failed. The lock is freed when _turn is dropped
}

// ── mutations ──
/// One line of a list = `- {file: rust/…, old: "…", new: "…", tests: "…"}` (a comment may follow). Double quotes = the same escapes as JSON, single quotes = only ''.
pub fn mutations(text: &str) -> Res<Vec<HashMap<String, String>>> {
    text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty() && !l.trim_start().starts_with('#')).map(|(n, l)| item(l).ok_or_else(|| format!("line {}: could not be read — {}", n + 1, l.chars().take(80).collect::<String>()))).collect()
}
fn item(l: &str) -> Option<HashMap<String, String>> {
    let (mut t, mut out) = (l.strip_prefix("- {")?, HashMap::new());
    loop {
        let (k, rest) = t.trim_start().split_once(':')?;
        let rest = rest.trim_start();
        let n = match rest.as_bytes().first()? {
            b'"' => { let mut esc = false; rest.char_indices().skip(1).find(|(_, c)| { let end = *c == '"' && !esc; esc = *c == '\\' && !esc; end })?.0 + 1 }
            b'\'' => { let mut i = 1; loop { i += rest[i..].find('\'')? + 1; if !rest[i..].starts_with('\'') { break i } i += 1 } }
            _ => rest.find([',', '}'])?,
        };
        let v = match rest.as_bytes()[0] { b'"' => serde_json::from_str(&rest[..n]).ok()?, b'\'' => rest[1..n - 1].replace("''", "'"), _ => rest[..n].trim().into() };
        out.insert(k.trim().to_string(), v);
        t = rest[n..].trim_start();
        if t.starts_with('}') { return Some(out) }
        t = t.strip_prefix(',')?;
    }
}
const LATE: &str = "\nran into the time limit\n";
/// Result of running only the chosen tests. A mutation that never ends (orders keep piling up) = time limit → the test program is killed too.
fn try_tests(root: &Path, tests: &[String], limit: Duration) -> Res<(bool, String)> {
    if ui(tests) {
        let mut c = Command::new("node");
        c.current_dir(root.join("webapp")).args(["node_modules/vitest/vitest.mjs", "run", "--no-file-parallelism"]).args(tests.iter().map(|t| t.trim_start_matches("webapp/")));
        return watch(c, limit);
    }
    let crates: BTreeSet<String> = ls(&root.join("rust"))?.into_iter().filter(|d| tests.iter().any(|t| d.join(format!("tests/{t}.rs")).exists())).map(|d| d.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect();      // build only the crates that hold the tests
    let mut a: Vec<&str> = crates.iter().flat_map(|k| ["-p", k.as_str()]).collect();
    for t in tests { match t.strip_prefix("bin:") { Some(b) => a.extend(["-p", b, "--bin", b]), None => a.extend(["--test", t]) } }      // bin:name = the tests inside an executable
    run_cargo(root, &a, limit)
}
/// Always an optimised build — without it the test that replays 7 years does not end in 9 minutes, hits the time limit, and that reads as 'caught' (12-28).
fn run_cargo(root: &Path, which: &[&str], limit: Duration) -> Res<(bool, String)> {
    let mut c = cargo(root);
    c.args(["test", "-q", "--no-fail-fast", "--release"]).args(which);
    c.args(["--", "--skip", "every_list_in_the_repository_reads"]);      // the test that looks for the quotes of the lists in the code — with a mutation in, it always fails and everything would be 'caught'
    c.env("CARGO_TARGET_DIR", root.join("rust/target/mutate"));
    watch(c, limit)
}
/// Are these screen tests — their names start with webapp/ (screen and Rust tests are not mixed in one run).
fn ui(tests: &[String]) -> bool { tests.iter().all(|t| t.starts_with("webapp/")) }
fn watch(mut c: Command, limit: Duration) -> Res<(bool, String)> {
    use std::os::unix::process::CommandExt;
    let log = std::env::temp_dir().join(format!("at_ops_mutate_{}_{:?}.log", std::process::id(), std::thread::current().id()));
    let f = File::create(&log).map_err(|e| e.to_string())?;
    let mut p = c.stdin(Stdio::null()).stdout(f.try_clone().map_err(|e| e.to_string())?).stderr(f).process_group(0).spawn().map_err(|e| format!("running the tests: {e}"))?;
    let t0 = Instant::now();
    let mut late = false;
    let ok = loop {
        if let Some(s) = p.try_wait().map_err(|e| e.to_string())? { break s.success() }
        if t0.elapsed() > limit || stopped() {
            Command::new("kill").args(["-9", "--", &format!("-{}", p.id())]).status().ok();      // may fail when it has already ended — the next line waits for the end. Without -- the kill of Debian 12 returns 0 and ends nothing
            p.wait().map_err(|e| format!("running the tests: {e}"))?;
            late = !stopped();
            break false;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let s = std::fs::read(&log).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("{}: {e}", log.display()))?;
    std::fs::remove_file(&log).ok();      // a temp file — the next run overwrites it
    Ok((ok, if late { s + LATE } else { s }))
}
/// Puts the broken file back, however this ends.
struct Undo<'a>(&'a Path, String, Option<PathBuf>);
impl Drop for Undo<'_> {
    fn drop(&mut self) {
        if let Err(e) = replace(self.0, &self.1) { eprintln!("⚠️ could not be put back — put it back with git: {e}"); return }      // git stays locked: what is broken must not be committed
        if let Some(l) = &self.2 { if let Err(e) = std::fs::remove_file(l) { eprintln!("⚠️ {}: {e} — remove it by hand", l.display()) } }
    }
}
/// While a fault is in the code git's own lock is held, so that it cannot be committed (2027-01-02: a commit was made in the middle of a run and only by luck held none). None = not a git folder.
fn no_commit(root: &Path) -> Res<Option<PathBuf>> {
    let o = Command::new("git").args(["rev-parse", "--git-path", "index.lock"]).current_dir(root).output().map_err(|e| format!("git: {e}"))?;
    if !o.status.success() { return Ok(None) }
    let l = root.join(String::from_utf8_lossy(&o.stdout).trim());
    for _ in 0..100 {
        match File::create_new(&l) { Ok(_) => return Ok(Some(l)), Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => std::thread::sleep(Duration::from_millis(100)), Err(e) => return Err(format!("{}: {e}", l.display())) }
    }
    Err(format!("{} is there: a git command is running, or a run was killed with its fault still in the code — look at `git diff`, then remove the file", l.display()))
}

/// Breaks one place per entry and sees whether the tests catch it. Returns = missed, failed builds, quotes not found.
pub fn mutate(root: &Path, list: &Path, tests: &[String], only: &[usize], limit: Duration, lock: Option<&Path>) -> Res<Vec<String>> {
    let l = mutations(&std::fs::read_to_string(list).map_err(|e| format!("{}: {e}", list.display()))?)?;
    // Takes its turn anew for each entry — holding the lock for the whole list keeps deploys and reviews waiting for tens of minutes (12-27: 34 and 36 minutes)
    let mine = || lock.map(|p| turn(p, false, calm)).transpose();
    let first = mine()?;
    let base = try_tests(root, tests, Duration::from_secs(1800))?;
    drop(first);
    if let (false, out) = base { println!("{}", out.lines().rev().take(15).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")); return Err("the original fails — failed tests are repaired first".into()) }      // the first run includes the build, so it gets a long limit
    if let Some(i) = only.iter().find(|i| **i >= l.len()) { return Err(format!("--only {i}: the list has only 0~{}", l.len() as i64 - 1)) }
    let (mut bad, mut ran, mut other) = (vec![], 0, 0);
    for (i, m) in l.iter().enumerate() {
        let get = |k: &str| m.get(k).ok_or_else(|| format!("#{i}: no {k}"));
        let (f, old, new) = (root.join(get("file")?), get("old")?, get("new")?);
        let file = get("file")?;
        if (file.starts_with("webapp/") || file.starts_with("dashboard/")) != ui(tests) { other += 1; continue }      // by folder, not by ending: shell scripts are tested from Rust, and four of them were left out of a "pass" (2027-01-02)
        if !only.is_empty() && !only.contains(&i) {
            // an entry left out is still looked up: changing a line makes older entries stale, and the gate found that only an hour later (01-01)
            if std::fs::read_to_string(&f).map_or(0, |s| s.matches(old.as_str()).count()) != 1 { println!("not found #{i} (not chosen)"); bad.push(format!("not found #{i}")) }
            continue;
        }
        if stopped() { return Err("stop signal — put back and ended".into()) }
        ran += 1;
        if lock.is_some() { std::thread::sleep(Duration::from_secs(1)) }      // taken again right after it is freed, the waiting work could not get in
        let _turn = mine()?;
        let src = std::fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))?;
        let head: String = old.chars().take(60).collect();
        if src.matches(old.as_str()).count() != 1 { println!("not found #{i} {head}"); bad.push(format!("not found #{i}")); continue }
        let back = Undo(&f, src, no_commit(root)?);
        std::fs::write(&f, back.1.replace(old.as_str(), new)).map_err(|e| format!("{}: {e}", f.display()))?;
        let mut r = try_tests(root, tests, limit);
        // When the chosen tests did not catch it, all tests of that crate once more — a forgotten test name gave a false 'missed' several times (12-27, 28)
        let all = Duration::from_secs(1800);
        let whole = get("file")?.strip_prefix("rust/").and_then(|p| p.split('/').next()).filter(|_| matches!(r, Ok((true, _))) && !ui(tests) && !stopped());
        if let Some(k) = whole { r = run_cargo(root, &["-p", k], all) }
        drop(back);
        // in a crate with tests that break on the original too (a working copy without data) such a failure catches nothing
        if let (Some(k), Ok((false, _))) = (whole, &r) { if !run_cargo(root, &["-p", k], all)?.0 { println!("  {k}: some tests break on the original too, so the whole crate cannot decide"); r = Ok((true, String::new())) } }
        let (ok, out) = r?;
        if stopped() { return Err("stop signal — put back and ended".into()) }
        // caught = the tests broke — cargo not running at all (disk, lock) does not count as caught
        let v = if ["could not compile", "Failed Suites"].iter().any(|w| out.contains(w)) { "build failed" } else if ok { "missed" } else if [LATE, "test failed", "target failed", "targets failed", "Failed Tests"].iter().any(|w| out.contains(w)) { "caught" } else { "could not run" };
        let who: Vec<&str> = out.lines().filter(|l| l.starts_with("    ") && l.trim().starts_with(char::is_alphabetic) && !l.trim().contains(' ')).map(str::trim).collect::<BTreeSet<_>>().into_iter().take(3).collect();
        println!("{v} #{i} {head} {who:?}{}", if whole.is_some() && v == "caught" { " — by a test that is not in --tests" } else { "" });
        if v != "caught" { bad.push(format!("{v} #{i}")) }
    }
    if ran == 0 { return Err("not one entry was run — screen tests (webapp/…) run only the entries of webapp/ and dashboard/, Rust tests only the others".into()) }
    if other > 0 { println!("{other} entries were not run: they need {} tests", if ui(tests) { "Rust" } else { "screen (webapp/…)" }) }
    Ok(bad)
}

// ── comparing trades ──
pub fn trades(p: &Path) -> Res<Vec<Value>> {
    let t = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let e = |x: serde_json::Error| format!("{}: {x}", p.display());
    if p.extension().is_some_and(|x| x == "jsonl") { return Ok(t.lines().map(serde_json::from_str::<Value>).collect::<Result<Vec<_>, _>>().map_err(e)?.into_iter().filter(|v| v.get("pnl_usd").is_some()).collect()) }
    serde_json::from_str::<Value>(&t).map_err(e)?["trades"].as_array().cloned().ok_or_else(|| format!("{}: no trade list", p.display()))
}
/// A trade with only side, times (s) and prices — the CSV of at-lab has no size and no dollar profit.
#[derive(Clone, Debug, PartialEq)]
pub struct Bare { pub symbol: String, pub long: bool, pub opened: f64, pub closed: f64, pub entry: f64, pub exit: f64 }
fn bare(symbol: &str, long: bool, opened: &str, closed: &str, entry: Option<f64>, exit: Option<f64>) -> Res<Bare> {
    let t = |s: &str| at_runtime::replay::parse_iso(s).map(|u| u as f64 / 1e6);
    let (opened, closed) = (t(opened)?, t(closed)?);
    match (entry, exit) {
        (Some(entry), Some(exit)) if [entry, exit].iter().all(|x| x.is_finite() && *x > 0.0) && closed >= opened && !symbol.is_empty() => Ok(Bare { symbol: symbol.into(), long, opened, closed, entry, exit }),
        _ => Err(format!("odd symbol, time or price of a trade: {symbol} {opened}~{closed} {entry:?} {exit:?}")),
    }
}
/// The CSV of `at-lab --trades`. The same trades are repeated for each cost, so only the first cost. Refused when exchanges, markets, intervals or sets are mixed — nothing says which one to compare.
pub fn lab_trades(p: &Path) -> Res<Vec<Bare>> {
    let at = |e: String| format!("{}: {e}", p.display());
    let mut l = crate::text::csv(&std::fs::read_to_string(p).map_err(|e| at(e.to_string()))?).into_iter();
    let head = l.next().ok_or_else(|| at("empty file".into()))?;
    let col = |n: &str| head.iter().position(|h| h == n).ok_or_else(|| at(format!("no column {n} — not a CSV of at-lab --trades")));
    let cell = ["venue", "market", "tf", "set"].map(col).into_iter().collect::<Res<Vec<_>>>()?;
    let [cost, symbol, side, opened, closed, entry, exit] = ["cost", "symbol", "side", "opened", "closed", "entry", "exit"].map(col);
    let (cost, symbol, side, opened, closed, entry, exit) = (cost?, symbol?, side?, opened?, closed?, entry?, exit?);
    let rows: Vec<Vec<String>> = l.collect();
    let Some(first) = rows.first().cloned() else { return Ok(vec![]) };
    let mut out: Vec<Bare> = vec![];
    for r in &rows {
        if r.len() != head.len() { return Err(at(format!("a line with another number of columns (a cut file?): {}", r.join(",")))) }
        if cell.iter().any(|c| r[*c] != first[*c]) { return Err(at("several exchanges, markets, intervals or parameter sets — pick one of each to compare".into())) }
        if r[cost] != first[cost] { continue }
        let long = match r[side].as_str() { "1" => true, "-1" => false, x => return Err(at(format!("unknown direction {x:?}"))) };
        let b = bare(&r[symbol], long, &r[opened], &r[closed], r[entry].parse().ok(), r[exit].parse().ok()).map_err(at)?;
        if out.contains(&b) { return Err(at(format!("the same trade twice: {}", r.join(",")))) }
        out.push(b);
    }
    Ok(out)
}
/// A trade of a settlement or replay → the same form.
fn from_ledger(r: &Value) -> Res<Bare> {
    let m = match &r["metadata"] { Value::String(s) => Value::Object(crate::text::meta(s)?), v => v.clone() };
    let long = match m["side"].as_str().or(m["direction"].as_str()) { Some("long") => true, Some("short") => false, x => return Err(format!("unknown direction {x:?} — only strategies that buy and sell one symbol are compared: {} {}", r["engine"], r["opened_at"])) };
    let s = |k: &str| r[k].as_str().unwrap_or("");
    bare(s("symbol"), long, s("opened_at"), s("closed_at"), m["entry_price"].as_f64(), m["exit_price"].as_f64())
}
/// An engine acts a few seconds after the bar closes — up to this many seconds counts as the same time.
const SAME_S: f64 = 60.0;
/// The candidate fills at the bar open, the engine at a price with book and delay on top (at most 0.085% measured on an operating engine). Larger = a different price.
const SAME_PX: f64 = 0.001;
#[derive(Debug, Default)]
pub struct Lined { pub pairs: Vec<(Bare, Bare)>, pub gone: Vec<Bare>, pub more: Vec<Bare> }
/// A pair = symbol, side, entry time (within SAME_S). Two at the same time: the one whose exit time is nearer.
pub fn line_up(a: &[Bare], b: &[Bare]) -> Lined {
    let (mut out, mut left) = (Lined::default(), b.to_vec());
    for x in a {
        let far = |y: &Bare| (y.closed - x.closed).abs();
        let near = (0..left.len()).filter(|i| { let y = &left[*i]; y.symbol == x.symbol && y.long == x.long && (y.opened - x.opened).abs() <= SAME_S }).min_by(|i, j| far(&left[*i]).total_cmp(&far(&left[*j])));
        match near { Some(i) => out.pairs.push((x.clone(), left.remove(i))), None => out.gone.push(x.clone()) }
    }
    out.more = left;
    out
}
/// Trades of at-lab and trades of a settlement. Returns = how many differ.
fn compare_bare(a: &[Bare], b: &[Bare]) -> usize {
    let l = line_up(a, b);
    let off = |x: f64, y: f64| (y / x - 1.0).abs();
    let (same, late): (Vec<_>, Vec<_>) = l.pairs.iter().partition(|(x, y)| (x.closed - y.closed).abs() <= SAME_S);
    let (ins, outs): (Vec<f64>, Vec<f64>) = (l.pairs.iter().map(|(x, y)| off(x.entry, y.entry)).collect(), same.iter().map(|(x, y)| off(x.exit, y.exit)).collect());
    let px: Vec<_> = l.pairs.iter().filter(|(x, y)| off(x.entry, y.entry) > SAME_PX || (x.closed - y.closed).abs() <= SAME_S && off(x.exit, y.exit) > SAME_PX).collect();
    let one = |r: &Bare| { let t = |s: f64| at_runtime::replay::iso_naive((s * 1e6) as i64); format!("{} {} {}~{} {}→{}", r.symbol, if r.long { "long" } else { "short" }, t(r.opened), t(r.closed), r.entry, r.exit) };
    let top = |v: &[f64]| if v.is_empty() { "none".to_string() } else { format!("{:.3}%", v.iter().fold(0.0f64, |m, x| m.max(*x)) * 100.0) };
    println!("before {} · after {} · pairs {} · before only {} · after only {} · another close time {} · another price {}", a.len(), b.len(), l.pairs.len(), l.gone.len(), l.more.len(), late.len(), px.len());
    println!("  size and P&L were not compared (at-lab gives returns on capital, the settlement dollars). Times within {SAME_S} s and prices within {}% count as the same — largest gap: entry {} · exit at the same time {}", SAME_PX * 100.0, top(&ins), top(&outs));
    for (t, v) in [("before only", &l.gone), ("after only", &l.more)] { for r in v.iter().take(15) { println!("  {t} {}", one(r)) } }
    for (t, v) in [("close time", &late), ("price", &px)] { for (x, y) in v.iter().take(15) { println!("  {t} {} → {}", one(x), one(y)) } }
    let differs = l.pairs.iter().filter(|p| late.iter().chain(&px).any(|q| std::ptr::eq(*q, *p))).count();      // a pair that differs in both time and price counts once
    l.gone.len() + l.more.len() + differs
}
pub type Diff<'a> = (Vec<&'a Value>, Vec<&'a Value>, Vec<(&'a Value, &'a Value)>);
/// (only before, only after, changed values) — a pair = strategy, symbol, time opened (two at the same time go in order), values = time closed, size, profit.
pub fn diff<'a>(a: &'a [Value], b: &'a [Value]) -> Diff<'a> {
    fn keyed(l: &[Value]) -> BTreeMap<(String, String, String, usize), &Value> {
        let (mut n, mut out) = (HashMap::new(), BTreeMap::new());
        for r in l {
            let s = |k: &str| r[k].as_str().unwrap_or("").to_string();      // rows without the field pair up with each other and go on to the comparison of values
            let k = (s("engine"), s("symbol"), s("opened_at"));
            let i = n.entry(k.clone()).and_modify(|x| *x += 1).or_insert(0usize);
            out.insert((k.0, k.1, k.2, *i), r);
        }
        out
    }
    let (x, y) = (keyed(a), keyed(b));
    let same = |p: &Value, q: &Value| p["closed_at"] == q["closed_at"] && ["size_usd", "pnl_usd"].iter().all(|k| matches!((p[k].as_f64(), q[k].as_f64()), (Some(u), Some(v)) if (u - v).abs() < 1e-6));
    (x.iter().filter(|(k, _)| !y.contains_key(k)).map(|e| *e.1).collect(), y.iter().filter(|(k, _)| !x.contains_key(k)).map(|e| *e.1).collect(),
     x.iter().filter_map(|(k, p)| y.get(k).filter(|q| !same(p, q)).map(|q| (*p, *q))).collect())
}
/// Compares two lists of trades and writes what differs. Returns = how many differ.
pub fn compare(a: &Path, b: &Path) -> Res<usize> {
    let lab = |p: &Path| p.extension().is_some_and(|x| x == "csv");
    if lab(a) || lab(b) {
        let read = |p: &Path| if lab(p) { lab_trades(p) } else { trades(p)?.iter().map(from_ledger).collect::<Res<Vec<_>>>().map_err(|e| format!("{}: {e}", p.display())) };
        let (x, y) = (read(a)?, read(b)?);
        if x.is_empty() || y.is_empty() { return Err(format!("0 trades (before {} · after {}) — look first whether the replay ran", x.len(), y.len())) }
        return Ok(compare_bare(&x, &y));
    }
    let (a, b) = (trades(a)?, trades(b)?);
    if a.is_empty() || b.is_empty() { return Err(format!("0 trades (before {} · after {}) — look first whether the replay ran", a.len(), b.len())) }
    if a[0].get("closed_at").is_none() {               // US stocks = a list of buys and sales. There are no pairs of entry and exit, so they are matched in order
        let n = (0..a.len().max(b.len())).filter(|i| a.get(*i) != b.get(*i)).count();
        println!("before {} · after {} · lines that differ {n}", a.len(), b.len());
        return Ok(n);
    }
    let (gone, more, chg) = diff(&a, &b);
    let one = |r: &Value| format!("{} {}~{} ${} P&L {}", r["symbol"].as_str().unwrap_or("?"), r["opened_at"].as_str().unwrap_or("?"), r["closed_at"].as_str().unwrap_or("?"), r["size_usd"], r["pnl_usd"]);
    println!("before {} · after {} · before only {} · after only {} · other values {}", a.len(), b.len(), gone.len(), more.len(), chg.len());
    for (t, l) in [("before only", &gone), ("after only", &more)] { for r in l.iter().take(15) { println!("  {t} {}", one(r)) } }
    for (p, q) in chg.iter().take(15) { println!("  differs {} → {}", one(p), one(q)) }
    Ok(gone.len() + more.len() + chg.len())
}
/// Strategies whose trades or holdings differ within the span the settlement before saw (up to `end` of its file). What came later, because the new one runs longer, is not counted.
pub fn settle_diff(old: &Path, new: &Path) -> Res<Vec<String>> {
    let mut files: Vec<PathBuf> = ls(old)?.into_iter().filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    let (mut out, mut seen) = (vec![], 0);
    for p in files {
        if at_engines::spec::read_json(&p)?.get("trades").is_none() { continue }      // a file that is no list of trades (the summary)
        let a = trades(&p)?;
        seen += 1;
        let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let to = new.join(p.file_name().unwrap_or_default());
        if !to.exists() { out.push(format!("{name}: not in the new settlement")); continue }
        let mut b = trades(&to)?;
        if a.first().or(b.first()).is_some_and(|r| r.get("closed_at").is_none()) {           // US stocks = a list of buys and sales
            // Rows that differ only in the last digits are the same row: the source of daily bars rewrites the fourth decimal of adjusted prices every day (measured 12-28 and 29: prices up to 1.3e-6 relative, amounts up to 2 cents — it adds up in strategies that roll the whole wallet). Text fields (date, symbol, side) must be equal
            let same = |x: &Value, y: &Value| match (x.as_object(), y.as_object()) { (Some(p), Some(q)) => p.len() == q.len() && p.iter().all(|(k, a)| match (a.as_f64(), q.get(k).and_then(Value::as_f64)) { (Some(a), Some(b)) => (a - b).abs() <= if k == "price" { 2e-6 * a.abs().max(b.abs()) } else { 0.0101 + 1e-5 * a.abs().max(b.abs()) }, _ => q.get(k) == Some(a) }), _ => x == y };
            if b.len() < a.len() || !a.iter().zip(&b).all(|(x, y)| same(x, y)) { out.push(format!("{name}: the order list differs")) }
            continue;
        }
        let at = |r: &Value| r["closed_at"].as_str().unwrap_or("").to_string();
        let last = a.iter().map(at).max().unwrap_or_default();
        let (was, is) = (at_engines::spec::read_json(&p)?, at_engines::spec::read_json(&to)?);
        let end = was["end"].as_str().and_then(|e| e.get(..19)).unwrap_or("").to_string();      // the settlement before ran up to here, past its last exit, and answered 'no trade'
        let key = |r: &Value| ["engine", "symbol", "opened_at"].map(|k| r[k].as_str().unwrap_or("").to_string());
        let entered = |v: &Value| v["trades"].as_array().into_iter().chain(v["open_rows"].as_array()).flatten().map(key).filter(|k| k[2] < end).collect::<std::collections::BTreeSet<_>>();
        let left = was["unsettled"].as_u64().filter(|n| *n > 0).map(|n| format!(" · the last settlement ended with {n} transfer windows not filled (the data may be the cause)")).unwrap_or_default();      // old settlement files do not have this field = unknown, not added
        let (was, is) = (entered(&was), entered(&is));
        b.retain(|r| at(r) <= last || at(r) < end);
        let (g, m, c) = diff(&a, &b);
        let held = was.symmetric_difference(&is).filter(|k| !g.iter().chain(&m).any(|r| key(r) == **k)).count();      // holdings opened in that span that only one side has
        if g.len() + m.len() + c.len() + held > 0 { out.push(format!("{name}: before only {} · after only {} · other values {}{}", g.len(), m.len(), c.len(), if held > 0 { format!(" · holdings that differ {held}") } else { String::new() }) + &left) }
    }
    if seen == 0 { return Err(format!("{}: no earlier settlement to compare with", old.display())) }
    Ok(out)
}

// ── all tests ──
/// How many test files run at once — this Mac runs the operation (paper trading) as well.
pub const SIDE: usize = 4;
/// All Rust tests, several files (executables) at a time; cargo test runs them one by one. Longest first (tests.tsv of the run before). Returns = the files that failed.
pub fn suite(root: &Path, out: &Path, side: usize) -> Res<Vec<String>> {
    let t0 = Instant::now();
    let logs = out.join("tests");
    crate::settle::run::clear(&logs)?;
    std::fs::create_dir_all(&logs).map_err(|e| format!("{}: {e}", logs.display()))?;
    let built = logs.join("build.out");
    let f = File::create(&built).map_err(|e| format!("{}: {e}", built.display()))?;
    let b = cargo(root).args(["test", "--release", "--locked", "--no-run", "--message-format=json-render-diagnostics"]).stdin(Stdio::null()).stderr(f).output().map_err(|e| format!("building the tests: {e}"))?;
    if !b.status.success() { return Ok(vec![format!("building the tests — {}", built.display())]) }
    let mut l: Vec<(String, PathBuf, PathBuf)> = vec![];      // name · executable · folder it runs in (that crate — the same as cargo test)
    for v in String::from_utf8_lossy(&b.stdout).lines().filter(|x| x.starts_with('{')).map(|x| serde_json::from_str::<Value>(x).map_err(|e| format!("cargo's answer: {e}"))) {
        let v = v?;
        let (Some(exe), true) = (v["executable"].as_str(), v["profile"]["test"] == true) else { continue };
        let at = Path::new(v["manifest_path"].as_str().ok_or("cargo's answer does not say where the crate is")?).parent().ok_or("no crate folder")?.to_path_buf();
        let kind = if v["target"]["kind"][0] == "test" { "" } else { "inner " };
        l.push((format!("{} {kind}{}", at.file_name().unwrap_or_default().to_string_lossy(), v["target"]["name"].as_str().unwrap_or("?")), exe.into(), at));
    }
    if l.is_empty() { return Err("not one test to run".into()) }
    let last = out.join("tests.tsv");
    let was: HashMap<String, f64> = std::fs::read_to_string(&last).unwrap_or_default().lines().filter_map(|x| x.split_once('\t').and_then(|(n, r)| Some((n.to_string(), r.split('\t').next()?.parse().ok()?)))).collect();      // not there the first time — it only decides the order
    let long = |n: &str| was.get(n).copied().unwrap_or(f64::MAX);
    l.sort_by(|a, b| long(&b.0).total_cmp(&long(&a.0)));
    let (next, done) = (std::sync::atomic::AtomicUsize::new(0), std::sync::Mutex::new(vec![]));
    std::thread::scope(|s| for _ in 0..side.max(1) { s.spawn(|| while let Some((name, exe, at)) = l.get(next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) {
        let (t, log) = (Instant::now(), logs.join(format!("{}.out", name.replace(' ', "_"))));
        let r = (|| {
            let f = File::create(&log).map_err(|e| e.to_string())?;
            let s = Command::new(exe).current_dir(at).env("PATH", crate::path_with_cargo()).stdin(Stdio::null()).stdout(f.try_clone().map_err(|e| e.to_string())?).stderr(f).status().map_err(|e| e.to_string())?;
            let o = std::fs::read(&log).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| e.to_string())?;
            tally(&o).filter(|x| s.success() && x.1 == 0).map(|x| x.0).ok_or_else(|| format!("{s} · {}", o.lines().filter(|x| x.ends_with("FAILED") || x.contains("panicked at")).take(4).collect::<Vec<_>>().join(" / ")))
        })();
        done.lock().unwrap_or_else(|e| e.into_inner()).push((name.clone(), t.elapsed().as_secs_f64(), r, log));
    }); });
    let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    if done.len() != l.len() { return Err(format!("only {1} of {0} bundles ran", l.len(), done.len())) }
    done.sort_by(|a, b| b.1.total_cmp(&a.1));
    std::fs::write(&last, done.iter().map(|(n, s, r, _)| format!("{n}\t{s:.1}\t{}\n", r.as_ref().map_or("failed".into(), usize::to_string))).collect::<String>()).map_err(|e| format!("{}: {e}", last.display()))?;
    println!("rust: passed {} · bundles {}, {side} at a time · {:.0} s (one after another {:.0} s) · longest {}", done.iter().filter_map(|x| x.2.as_ref().ok()).sum::<usize>(), done.len(), t0.elapsed().as_secs_f64(), done.iter().map(|x| x.1).sum::<f64>(), done.iter().take(3).map(|x| format!("{} {:.0} s", x.0, x.1)).collect::<Vec<_>>().join(" · "));
    Ok(done.into_iter().filter_map(|(n, _, r, log)| r.err().map(|e| format!("test {n}: {e} — {}", log.display()))).collect())
}
/// Chosen tests of one crate. Returns = what failed and why. Nothing that ran is a failure too: for cargo a misspelt name is "0 passed" and exit code 0.
pub fn some(root: &Path, krate: &str, files: &[String], name: &str) -> Res<Vec<String>> {
    let mut c = cargo(root);
    c.args(["test", "--release", "--no-fail-fast", "-p", krate]);
    for f in files { c.args(["--test", f]); }
    if !name.is_empty() { c.arg(name); }
    let o = c.stdin(Stdio::null()).output().map_err(|e| format!("cargo: {e}"))?;
    let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    let sums: Vec<(usize, usize)> = out.lines().filter_map(tally).collect();
    let (good, bad) = sums.iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    println!("passed {good} · failed {bad} · bundles {}", sums.len());
    let mut l: Vec<String> = out.split("\n---- ").skip(1).map(|s| s.split("\nfailures:").next().unwrap_or(s).trim().chars().take(1500).collect()).collect();
    if !o.status.success() && l.is_empty() { l.push(format!("{}: {}", o.status, err.lines().filter(|x| !x.trim_start().starts_with("Compiling")).take(40).collect::<Vec<_>>().join("\n"))) }
    if o.status.success() && good == 0 { l.push(format!("no test ran: -p {krate} {} {name}", files.join(" "))) }
    Ok(l)
}
/// The last line of a test executable → (passed, failed). None without that line — it ended before running everything.
pub fn tally(o: &str) -> Option<(usize, usize)> {
    let l = o.lines().rev().find(|x| x.starts_with("test result: "))?;
    let n = |w: &str| l.split(['.', ';']).find_map(|p| p.trim().strip_suffix(w)?.trim().parse().ok());
    Some((n(" passed")?, n(" failed")?))
}

// ── the gate ──
/// All Rust tests → settlement → trade by trade against the settlement before. Code with broken tests does not overwrite a settlement. The caller takes the lock: at-ops lock --first at-ops gate
pub fn gate(root: &Path, me: &Path) -> Res<Vec<String>> {
    let out = root.join("results/gate");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    println!("{}", crate::sh_in(root, &["git", "log", "--oneline", "-1"])?.trim());
    let step = |name: &str, c: &mut Command| -> Res<bool> {
        let (t0, log) = (Instant::now(), out.join(format!("{name}.out")));
        let f = File::create(&log).map_err(|e| format!("{}: {e}", log.display()))?;
        let s = c.stdin(Stdio::null()).stdout(f.try_clone().map_err(|e| e.to_string())?).stderr(f).status().map_err(|e| format!("{name}: {e}"))?;
        let t = std::fs::read(&log).map_or_else(|e| format!("could not read the log: {e}"), |b| String::from_utf8_lossy(&b).into_owned());
        let l: Vec<&str> = t.lines().collect();
        println!("{name}: {} · {:.0} s · {}\n    {}", s, t0.elapsed().as_secs_f64(), log.display(), l[l.len().saturating_sub(2)..].join("\n    "));
        Ok(s.success())
    };
    let bad = suite(root, &out, SIDE)?;
    if !bad.is_empty() { return Ok(bad) }
    against_the_last(&root.join("results/settlement"), &out, || step("settlement", Command::new(me).args(["settle", "--root"]).arg(root)))
}
/// Settles and compares with the settlement before. What it was compared with stays until a gate finds no difference: a second run would compare the changed code with itself and pass.
pub fn against_the_last(now: &Path, out: &Path, settle: impl FnOnce() -> Res<bool>) -> Res<Vec<String>> {
    let (old, open) = (out.join("settlement_prev"), out.join("differences.txt"));
    let note = |t: &str| crate::replace(&open, t);
    if open.exists() {
        println!("the gate before this one was not clean, so this one compares with the same earlier settlement again. The difference is meant (looked at, trade by trade)? Delete {} and run again:\n    {}", open.display(), std::fs::read_to_string(&open).map_err(|e| format!("{}: {e}", open.display()))?.trim_end().replace('\n', "\n    "));
    } else {
        crate::settle::run::clear(&old)?;      // files of an even older settlement mixed in would read as 'not in the new settlement'
        std::fs::create_dir_all(&old).map_err(|e| e.to_string())?;
        for p in ls(now)?.into_iter().filter(|p| p.is_file()) { std::fs::copy(&p, old.join(p.file_name().unwrap_or_default())).map_err(|e| format!("{}: {e}", p.display()))?; }
    }
    note("the settlement did not get to its end\n")?;
    if !settle()? { return Ok(vec!["settlement".into()]) }
    let bad: Vec<String> = settle_diff(&old, now)?.into_iter().map(|x| format!("settlement {x}")).collect();
    if bad.is_empty() { std::fs::remove_file(&open).map_err(|e| format!("{}: {e}", open.display()))? } else { note(&(bad.join("\n") + "\n"))? }
    Ok(bad)
}
/// Waits long enough to keep clear of a bar close (a heavy run is taken as 6 minutes).
pub fn calm() { stack::Ops::new(PathBuf::new()).wait(6.0) }
