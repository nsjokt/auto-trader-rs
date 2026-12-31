//! Runs a replay per strategy (all at once) → <raw>/<strategy>.json · eq_<stocks>.json.
//! Resuming: the working folder (state/<strategy>/data = ledger and wallet) is kept, and with the same start date, code and config only the new span after the last end is run — the same way of restoring as a restart in operation.
//! shortcut: it does not notice corrected past prices, use --full after correcting data.
use super::{feed, sha1, wallet};
use crate::{replace, run, Res};
use at_engines::spec::read_json;
use at_engines::registry::Feed;
use at_runtime::replay::{iso_utc, parse_iso};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How many times at most the transfer spans of kimp are fetched and run again. Beyond that, the number of spans left is written in the result (unsettled).
pub const ROUNDS: usize = 6;
/// jobs = the program that fetches data (without one, at-jobs built from the present code — tests put a fake here).
pub struct Job<'a> { pub root: &'a Path, pub data: &'a Path, pub raw: &'a Path, pub bot: &'a Path, pub start: &'a str, pub eq_start: &'a str, pub end: &'a str, pub full: bool, pub fetch: bool, pub jobs: Option<&'a Path>, pub minute_end: Option<i64>, pub store_end: Option<i64>, pub code: &'a str }

/// The executable built from the present code. cargo deletes target/release/<name> and puts it back even when nothing changed → a copy replaced only when the contents change is used.
pub fn build(root: &Path, name: &str) -> Res<PathBuf> {
    run(crate::cargo(root).args(["build", "--release", "-q", "-p", name]))?;
    let (src, dst) = (root.join("rust/target/release").join(name), root.join("rust/target/stable").join(name));
    let io = |e: std::io::Error| format!("{name}: {e}");
    std::fs::create_dir_all(root.join("rust/target/stable")).map_err(io)?;
    let new = std::fs::read(&src).map_err(io)?;
    if std::fs::read(&dst).ok().as_ref() != Some(&new) { let tmp = dst.with_extension("tmp"); std::fs::copy(&src, &tmp).map_err(io)?; std::fs::rename(&tmp, &dst).map_err(io)? }
    Ok(dst)
}

/// Hash of the code that replays (at-bot and the crates it uses), the strategy files (strategies/, may be missing) and the config — when it changes, from the start instead of resuming (trades of past spans may differ too).
pub fn code_hash(root: &Path) -> Res<String> {
    let rust = root.join("rust");
    let read = |p: &Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    let (mut todo, mut crates) = (vec!["at-bot".to_string()], BTreeSet::new());
    while let Some(c) = todo.pop() {
        if !crates.insert(c.clone()) { continue }
        let t = String::from_utf8_lossy(&read(&rust.join(&c).join("Cargo.toml"))?).into_owned();
        todo.extend(t.split("path = \"../").skip(1).filter_map(|x| x.split('"').next()).map(String::from));
    }
    let mut files = BTreeSet::from([root.join("config.yaml"), rust.join("Cargo.toml"), rust.join("Cargo.lock")]);
    let mut dirs: Vec<PathBuf> = crates.iter().flat_map(|c| [rust.join(c).join("src"), rust.join(c)]).chain([root.join("config")]).collect();
    if root.join("strategies").is_dir() { dirs.push(root.join("strategies")) }
    while let Some(d) = dirs.pop() {
        let top = d.parent() == Some(&rust);                       // directly under a crate only Cargo.toml (tests do not change the result)
        for e in std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))? {
            let p = e.map_err(|e| e.to_string())?.path();
            if p.is_dir() { if !top { dirs.push(p) } } else { files.insert(p); }
        }
    }
    let mut all = vec![];
    for f in &files { all.extend(f.strip_prefix(root).unwrap_or(f).to_string_lossy().as_bytes()); all.push(0); all.extend(read(f)?); all.push(0) }
    Ok(sha1(&all)?[..12].into())
}

fn at_bot(j: &Job, mode: &str, args: &[(&str, String)]) -> Res<()> {
    let mut c = Command::new(j.bot);
    c.arg(mode);
    for (k, v) in args { c.arg(format!("--{k}")).arg(v); }
    run(&mut c).map(|_| ())
}
fn show(p: &Path) -> String { p.to_string_lossy().into_owned() }
fn secs(us: i64) -> String { format!("{}", us as f64 / 1e6) }

/// Makes the spec of [a, z) (the input checks run here too) and replays it. The spec file is not kept.
fn replay(j: &Job, s: &str, a: i64, z: i64, out: &Path, state: Option<&Path>, set: impl Fn(&mut Value)) -> Res<()> {
    let f = out.with_extension("spec.json");
    let r = (|| {
        at_bot(j, "spec", &[("config", show(&j.root.join("config.yaml"))), ("data", show(j.data)), ("strategy", s.into()), ("start", secs(a)), ("end", secs(z)), ("out", show(&f))])?;
        let mut v = read_json(&f)?;
        match &mut v { Value::Array(l) => l.iter_mut().for_each(&set), one => set(one) }
        replace(&f, &v.to_string())?;
        let mut args = vec![("spec", show(&f)), ("data", show(j.data)), ("start", secs(a)), ("end", secs(z)), ("out", show(out))];
        if let Some(d) = state { args.push(("state", show(d))) }
        at_bot(j, "replay", &args)
    })();
    std::fs::remove_file(&f).ok();      // if it stays, the next run overwrites it
    r
}

fn ledger_trades(f: &Path) -> Res<Vec<Value>> {
    let db = |e: rusqlite::Error| format!("{}: {e}", f.display());
    let c = rusqlite::Connection::open_with_flags(f, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(db)?;      // being WAL, it sometimes cannot be opened read only
    let mut q = c.prepare("SELECT * FROM trades ORDER BY id").map_err(db)?;
    let names: Vec<String> = q.column_names().into_iter().map(String::from).collect();
    let rows = q.query_map([], |r| names.iter().enumerate().map(|(i, n)| {
        use rusqlite::types::ValueRef as V;
        Ok((n.clone(), match r.get_ref(i)? { V::Null => Value::Null, V::Integer(x) => json!(x), V::Real(x) => json!(x), V::Text(t) => json!(String::from_utf8_lossy(t)), V::Blob(_) => Value::Null }))
    }).collect::<Result<serde_json::Map<_, _>, _>>()).map_err(db)?;
    rows.map(|r| r.map(Value::Object).map_err(db)).collect()
}

fn copy_dir(a: &Path, b: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(b)?;
    for e in std::fs::read_dir(a)? { let p = e?.path(); let to = b.join(p.file_name().unwrap_or_default()); if p.is_dir() { copy_dir(&p, &to)? } else { std::fs::copy(&p, &to)?; } }
    Ok(())
}
pub(crate) fn clear(d: &Path) -> Res<()> { match std::fs::remove_dir_all(d) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", d.display())), _ => Ok(()) } }

/// One coin strategy.
fn coin(j: &Job, s: &str, cfg: &Value) -> Res<String> {
    let kind = at_engines::registry::find(s).and_then(|x| x.feed);
    let minute = kind.is_some_and(Feed::minutes);
    let day = |d: &str| parse_iso(&format!("{d}T00:00:00"));
    let end = day(j.end)?.min(j.minute_end.filter(|_| minute).unwrap_or(i64::MAX)).min(j.store_end.filter(|_| feed::stored(s)).unwrap_or(i64::MAX));
    let states = j.raw.join("state");
    let (wd, mark, res, bak) = (states.join(s), states.join(format!("{s}.json")), j.raw.join(format!("{s}.json")), states.join(format!("{s}.bak")));
    let key = json!({"start": j.start, "code": j.code});
    let meta = read_json(&mark).unwrap_or(Value::Null);                                   // missing or half written = from the start
    let resume = !j.full && meta["key"] == key && wd.is_dir() && res.exists();
    let from = if resume { parse_iso(meta["end"].as_str().unwrap_or(""))? } else { day(j.start)? };
    if resume && end <= from { return Ok("no new span".into()) }
    let io = |e: std::io::Error| format!("{s}: {e}");
    std::fs::create_dir_all(&states).map_err(io)?;
    match std::fs::remove_file(&mark) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)), _ => {} }      // if this run dies, the next one starts over (a folder half way through is not resumed)
    if !resume { clear(&wd)? }
    std::fs::create_dir_all(wd.join("data")).map_err(io)?;
    clear(&bak)?;
    copy_dir(&wd, &bak).map_err(io)?;
    let out = states.join(format!("{s}.jsonl"));
    let one = || -> Res<(Vec<Value>, Value)> {
        // When resuming, engine capital counts every trade of the ledger (the operating value = since the split → earlier trades would be missing)
        replay(j, s, from, end, &out, Some(&wd.join("data")), |v| v["since"] = json!("1970-01-01"))?;
        let text = std::fs::read_to_string(&out).map_err(io)?;
        let last: Value = serde_json::from_str(text.lines().last().unwrap_or("")).map_err(|e| format!("{s}: could not read the replay result {e}"))?;
        if !last["open"].is_object() || !last["open_rows"].is_array() { return Err(format!("{s}: the last line of the replay result is not the list of holdings — taken as cut off in between")) }
        std::fs::remove_file(&out).map_err(io)?;
        if let Some(g) = last["funding_gaps"].as_object().filter(|g| !g.is_empty()) { return Err(format!("the funding data does not cover the holding (after it funding counted as 0) — the funding file needs an update: {}", Value::Object(g.clone()))) }
        Ok((ledger_trades(&wd.join("data/trades.db"))?, last))
    };
    let (mut trades, mut last) = one()?;
    let mut note = String::new();
    let mut left = 0;
    if kind == Some(Feed::KrwPair) {      // transfer spans of the rebalancing run on 1m bars (minute by minute, like the bot) — fetching a span can move trades and make new spans → until none is empty
        let sec = at_engines::registry::find(s).map_or(s, |x| x.section());
        let set = &cfg[sec]["rebalance"]["transfer_coins"];
        let coins: Vec<String> = if set.is_null() || set == &json!([]) { ["XRP", "TRX", "XLM"].map(String::from).to_vec() } else { crate::names(set, &format!("{sec}.rebalance.transfer_coins"))? };
        let mut holes = feed::kimp_holes(j.data, &trades, &coins)?;
        for _ in 0..ROUNDS {
            if holes.is_empty() { break }
            if let Err(e) = if j.fetch { feed::kimp_windows(j.root, j.data, &holes, j.jobs) } else { Err("--no-fetch".into()) } { note = format!(" · ⚠️ {} kimp transfer windows have no 1-minute bars, estimated on 1-hour bars ({e})", holes.len()); break }
            clear(&wd)?;
            copy_dir(&bak, &wd).map_err(io)?;
            (trades, last) = one()?;
            holes = feed::kimp_holes(j.data, &trades, &coins)?;      // looked at again with the trades of the new run — after the last round too
        }
        left = holes.len();
        if left > 0 && note.is_empty() { note = format!(" · ⚠️ {left} kimp transfer windows still have no 1-minute bars after {ROUNDS} fetches — estimated on 1-hour bars, old trades may change in the next settlement") }
    }
    clear(&bak)?;
    if let Some(m) = last["left_out"].as_object() { note += &format!(" · ⚠️ bars left out (there twice, or without a price): {}", m.iter().map(|(f, n)| format!("{n} of {f}")).collect::<Vec<_>>().join(", ")) }
    let n = trades.len();
    replace(&res, &json!({"trades": trades, "open": last["open"], "open_rows": last["open_rows"], "end": iso_utc(end), "minute_guard": minute, "resumed_from": iso_utc(from), "unsettled": left, "left_out": last["left_out"]}).to_string())?;
    replace(&mark, &json!({"key": key, "end": iso_utc(end)}).to_string())?;
    Ok(format!("trades {n}{}{note}", if resume { " · resumed" } else { "" }))
}

/// One stock strategy — computed once a day, so always from the start with a new wallet.
/// The daily bars are adjusted for dividends, so prices already hold them → dividends are not added as cash again (paper trading deals at the real price of the day and gets them as cash).
fn stock(j: &Job, k: &str, cfg: &Value) -> Res<String> {
    let size = wallet(cfg, k)?;
    let day = |d: &str| parse_iso(&format!("{d}T00:00:00"));
    let out = j.raw.join(format!("eq_{k}.json"));
    replay(j, k, day(j.eq_start)?, day(j.end)?, &out, None, |v| { v["pay_dividends"] = json!(false); v["initial_capital"] = json!(size) })?;
    Ok(String::new())
}

/// One thread per strategy. A line when each ends, and every 30 s the list of those running (stderr) — 12-21: without progress nobody knew how far a settlement that hit its time limit had come.
pub fn all(j: &Job, coins: &[&str], stocks: &[&str], cfg: &Value) -> Res<()> {
    std::fs::create_dir_all(j.raw).map_err(|e| format!("{}: {e}", j.raw.display()))?;
    let (t0, n, mut bad) = (Instant::now(), coins.len() + stocks.len(), vec![]);
    let mut left: BTreeSet<&str> = coins.iter().chain(stocks).copied().collect();
    std::thread::scope(|sc| {
        let (tx, rx) = mpsc::channel();
        for s in coins { let tx = tx.clone(); sc.spawn(move || tx.send((*s, coin(j, s, cfg)))); }
        for k in stocks { let tx = tx.clone(); sc.spawn(move || tx.send((*k, stock(j, k, cfg)))); }
        drop(tx);
        loop {
            let min = || t0.elapsed().as_secs_f64() / 60.0;
            match rx.recv_timeout(Duration::from_secs(30)) {
                Ok((s, r)) => {
                    left.remove(s);
                    eprintln!("[settlement] {s} {} {:.1} min ({}/{n}) {}", if r.is_ok() { "done" } else { "failed" }, min(), n - left.len(), r.as_deref().unwrap_or(""));
                    if let Err(e) = r { bad.push(format!("{s}: {e}")) }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => eprintln!("[settlement] {:.1} min · running {}: {}", min(), left.len(), left.iter().copied().collect::<Vec<_>>().join(", ")),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    // a strategy whose thread died without an answer failed too
    bad.extend(left.iter().map(|s| format!("{s}: ended without an answer")));
    if bad.is_empty() { Ok(()) } else { Err(format!("the replay failed — {}", bad.join(" / "))) }
}
