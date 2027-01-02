//! Backup of ledgers and wallets — reports/db_backup/<Korean date>.tar.gz (the last one of the day), 14 kept. Earlier ones of the same day stay as <date>-<hhmmss>.tar.gz (another 14) — one is made at every deploy, and overwriting would lose the copy from before a bad deploy.
//! What goes in: trades.db · paper_state.db (missing = failure) · manual/trades.db · equity_paper/*.json · records that cannot be made again (live_judge*/ = the LLM judgement ledgers, and private strategies' signal logs = private::LOGS). live_judge_sns/raw/ (other people's posts) is left out and reported as left out. Prices, books and liquidations are large and can be fetched again or serve research only, so they are left out.
//! How to restore = skill deploy-verify, 'restoring a ledger'.
use at_runtime::replay::iso_naive;
use rusqlite::{backup::Backup, Connection, OpenFlags};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub type Res<T> = Result<T, String>;
pub type Counts = Vec<(String, i64)>;
const KEEP: usize = 14;
#[cfg(private)]
use crate::private::LOGS;
#[cfg(not(private))]
const LOGS: &[&str] = &[];

struct Tmp(PathBuf);
impl Drop for Tmp { fn drop(&mut self) { fs::remove_dir_all(&self.0).ok(); } }      // a temp folder — the backup is whole even if it stays

fn counts(c: &Connection) -> rusqlite::Result<Counts> {
    let names: Vec<String> = c.prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    names.into_iter().map(|n| Ok((n.clone(), c.query_row(&format!("SELECT COUNT(*) FROM \"{}\"", n.replace('"', "\"\"")), [], |r| r.get(0))?))).collect()
}

/// A copy of one moment even while the writer is alive. Rows are counted inside the same read transaction — so that rows added meanwhile do not make the counts differ.
fn copy(src: &Path, dst: &Path) -> Res<Counts> {
    let run = || -> rusqlite::Result<Counts> {
        let a = Connection::open_with_flags(src, OpenFlags::SQLITE_OPEN_READ_WRITE)?;      // do not create a missing ledger
        a.busy_timeout(Duration::from_secs(10))?;
        a.execute_batch("BEGIN")?;
        let n = counts(&a)?;
        let mut b = Connection::open(dst)?;
        Backup::new(&a, &mut b)?.run_to_completion(i32::MAX, Duration::from_millis(250), None)?;
        b.query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(()))?;                      // complete in the single .db file
        Ok(n)
    };
    run().map_err(|e| format!("{}: {e}", src.display()))
}

fn tar(args: &[&str]) -> Res<()> {
    let o = Command::new("tar").args(args).env("COPYFILE_DISABLE", "1").output().map_err(|e| format!("tar: {e}"))?;      // so that the Mac's tar does not slip in ._ files
    if o.status.success() { Ok(()) } else { Err(format!("tar: {}", String::from_utf8_lossy(&o.stderr).trim())) }
}

/// Is the unpacked copy sound, and does every table have as many rows as the ledger?
pub fn check(dir: &Path, name: &str, want: &Counts) -> Res<String> {
    let e = |x: rusqlite::Error| format!("unpacked copy {name}: {x}");
    let c = Connection::open_with_flags(dir.join(name), OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(e)?;
    let ok: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(e)?;
    if ok != "ok" { return Err(format!("the unpacked copy is broken {name}: {ok}")) }
    let got = counts(&c).map_err(e)?;
    if got != *want { return Err(format!("the unpacked copy has another number of rows than the ledger {name}: {got:?} / ledger {want:?}")) }
    Ok(format!("{name} {} tables {} rows", got.len(), got.iter().map(|x| x.1).sum::<i64>()))
}

/// A record appended line by line is kept up to its last whole line — so that a copy taken in mid-write holds no half line.
fn whole_lines(b: &[u8]) -> &[u8] { &b[..b.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1)] }

/// The files of a folder — an error if even one cannot be read (so that nothing is 'backed up' with a part missing).
fn list(d: &Path) -> Res<Vec<PathBuf>> { fs::read_dir(d).and_then(|l| l.map(|e| Ok(e?.path())).collect()).map_err(|e| format!("{}: {e}", d.display())) }

pub fn daily(data: &Path, dest: &Path, now: f64) -> Res<String> {
    let io = |p: &Path| { let p = p.display().to_string(); move |e: std::io::Error| format!("{p}: {e}") };
    let day = iso_naive(((now + 9.0 * 3600.0) * 1e6) as i64)[..10].to_string();
    let tmp = Tmp(std::env::temp_dir().join(format!("at-jobs-backup-{}", std::process::id())));
    let (inn, back) = (tmp.0.join("in"), tmp.0.join("back"));
    for d in [&inn.join("manual"), &inn.join("equity_paper"), &back, &dest.to_path_buf()] { fs::create_dir_all(d).map_err(io(d))? }

    // Wallets first, ledger after: the wallet copy inside the ledger is then the newer one, and a restore always gives a wallet that matches the ledger (ledger.rs state). The other way round, trades made in between would be in the wallet only
    let mut dbs = vec![];
    for n in ["paper_state.db", "trades.db"] { dbs.push((n, copy(&data.join(n), &inn.join(n))?)) }
    if let Some((n, _)) = dbs.iter().find(|d| d.1.is_empty()) { return Err(format!("{n}: not one table")) }
    let manual = data.join("manual/trades.db");
    if manual.exists() { dbs.push(("manual/trades.db", copy(&manual, &inn.join("manual/trades.db"))?)) }
    let mut files: Vec<String> = dbs.iter().map(|d| d.0.to_string()).collect();
    let wallets = data.join("equity_paper");
    if wallets.is_dir() {
        for f in list(&wallets)?.into_iter().filter(|p| p.extension().is_some_and(|x| x == "json")) {
            let name = format!("equity_paper/{}", f.file_name().unwrap().to_string_lossy());
            fs::copy(&f, inn.join(&name)).map_err(io(&f))?;
            files.push(name);
        }
    }
    let mut kept: Vec<(String, u64)> = vec![];      // (file, bytes)
    let mut dirs: Vec<PathBuf> = list(data)?.into_iter().filter(|p| p.is_dir() && p.file_name().is_some_and(|n| { let n = n.to_string_lossy(); n.starts_with("live_judge") || LOGS.contains(&&*n) })).collect();
    dirs.sort();
    let mut left = vec![];      // subfolders left out
    for d in dirs {
        let at = d.file_name().unwrap_or_default().to_string_lossy().into_owned();
        fs::create_dir_all(inn.join(&at)).map_err(io(&d))?;
        left.extend(list(&d)?.iter().filter(|p| p.is_dir()).map(|p| format!("{at}/{}", p.file_name().unwrap_or_default().to_string_lossy())));
        for f in list(&d)?.into_iter().filter(|p| p.is_file() && p.extension().is_some_and(|x| ["jsonl", "csv", "json", "txt"].iter().any(|e| x == *e))) {
            let name = format!("{at}/{}", f.file_name().unwrap_or_default().to_string_lossy());
            let all = fs::read(&f).map_err(io(&f))?;
            let b = if name.ends_with(".jsonl") || name.ends_with(".csv") { whole_lines(&all) } else { &all };
            fs::write(inn.join(&name), b).map_err(io(&f))?;
            kept.push((name.clone(), b.len() as u64));
            files.push(name);
        }
    }

    let (out, part) = (dest.join(format!("{day}.tar.gz")), Tmp2(dest.join(format!("{day}.{}.tmp", std::process::id()))));
    let (p, i, b) = (part.0.to_string_lossy(), inn.to_string_lossy(), back.to_string_lossy());
    let mut a = vec!["-czf", &*p, "-C", &*i];
    a.extend(files.iter().map(String::as_str));
    tar(&a)?;

    // Put in place only after unpacking and checking it — a backup that cannot be opened is never shown as there
    tar(&["-xzf", &p, "-C", &b])?;
    let mut said = vec![];
    for (name, want) in &dbs { said.push(check(&back, name, want)?) }
    for (name, n) in &kept { let got = fs::metadata(back.join(name)).map_err(io(&back.join(name)))?.len(); if got != *n { return Err(format!("the unpacked copy differs in size {name}: {got} / {n}")) } }
    if !kept.is_empty() { said.push(format!("{} files of decision ledgers and listing records", kept.len())) }
    if !left.is_empty() { said.push(format!("folders left out {}", left.join(", "))) }
    for name in files.iter().filter(|f| f.starts_with("equity_paper/")) {
        let v: Value = serde_json::from_slice(&fs::read(back.join(name)).map_err(io(&back.join(name)))?).map_err(|e| format!("not a stock wallet: {name} — {e}"))?;
        if !v.is_object() { return Err(format!("not a stock wallet: {name}")) }
        said.push(name.clone());
    }
    let named = |p: &PathBuf, len: usize, dash: &[usize]| p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".tar.gz")).is_some_and(|n| n.len() == len && n.starts_with("20") && n.bytes().enumerate().all(|(i, c)| if dash.contains(&i) { c == b'-' } else { c.is_ascii_digit() }));
    let (day_file, early) = (|p: &PathBuf| named(p, 10, &[4, 7]), |p: &PathBuf| named(p, 17, &[4, 7, 10]));
    // A ledger that came back empty is whole and countable too: 14 such days would push out the last archive with trades
    if let Some(last) = list(dest)?.into_iter().filter(|p| day_file(p) || early(p)).max() {
        let (old, rows) = (tmp.0.join("old"), |c: &Counts| c.iter().map(|x| x.1).sum::<i64>());
        fs::create_dir_all(&old).map_err(io(&old))?;
        let was = tar(&["-xzf", &last.to_string_lossy(), "-C", &old.to_string_lossy(), "trades.db"]).and_then(|()| Connection::open_with_flags(old.join("trades.db"), OpenFlags::SQLITE_OPEN_READ_ONLY).and_then(|c| counts(&c)).map_err(|e| e.to_string()));
        match (was, dbs.iter().find(|d| d.0 == "trades.db").map(|d| rows(&d.1))) {
            (Ok(w), Some(n)) if n * 2 < rows(&w) => return Err(format!("trades.db has {n} rows, {} had {} — not put in place and nothing deleted. If this is meant, move the old archives away", last.display(), rows(&w))),
            (Ok(_), _) => {}
            (Err(e), _) => said.push(format!("could not be compared with {}: {e}", last.display())),
        }
    }
    if out.exists() {      // an earlier copy of the same day stays, with the time it was made in its name
        let at = fs::metadata(&out).and_then(|m| m.modified()).map_err(io(&out))?.duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs_f64();
        let hms: String = iso_naive(((at + 9.0 * 3600.0) * 1e6) as i64)[11..19].replace(':', "");
        fs::rename(&out, dest.join(format!("{day}-{hms}.tar.gz"))).map_err(io(&out))?;
    }
    fs::rename(&part.0, &out).map_err(io(&out))?;

    let here = list(dest)?;
    let (mut days, mut extra): (Vec<&PathBuf>, Vec<&PathBuf>) = (here.iter().filter(|p| day_file(p)).collect(), here.iter().filter(|p| early(p)).collect());
    for l in [&mut days, &mut extra] { l.sort(); for old in &l[..l.len().saturating_sub(KEEP)] { fs::remove_file(old).map_err(io(old))? } }
    Ok(format!("backup OK → {} ({:.1} MB) · unpacked and checked: {}", out.display(), fs::metadata(&out).map_err(io(&out))?.len() as f64 / 1e6, said.join(" · ")))
}

/// A bundle left half made (already gone if it was moved into place).
struct Tmp2(PathBuf);
impl Drop for Tmp2 { fn drop(&mut self) { fs::remove_file(&self.0).ok(); } }      // after the move it is not there
