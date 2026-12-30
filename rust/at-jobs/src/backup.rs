//! 원장·지갑 백업 — reports/db_backup/<한국 날짜>.tar.gz(그날의 마지막 것), 14개 보관. 같은 날 앞서 뜬 것은 <날짜>-<시분초>.tar.gz 로 남긴다(따로 14개) — 배포마다 뜨므로, 덮으면 잘못된 배포 앞의 사본이 사라진다.
//! 담는 것: trades.db · paper_state.db(없으면 실패) · manual/trades.db · equity_paper/*.json · 다시 만들 수 없는 기록(live_judge*/ = LLM 판단 장부, and private strategies' signal logs = private::LOGS). live_judge_sns/raw/(남의 원 글)는 담지 않고 그렇다고 적는다. 시세·호가·청산 기록은 크고 다시 받거나 연구에만 쓰여 담지 않는다.
//! 되돌리는 차례 = 스킬 deploy-verify '원장 되살리기'.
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
impl Drop for Tmp { fn drop(&mut self) { fs::remove_dir_all(&self.0).ok(); } }      // 임시 폴더 — 남아도 백업은 온전하다

fn counts(c: &Connection) -> rusqlite::Result<Counts> {
    let names: Vec<String> = c.prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    names.into_iter().map(|n| Ok((n.clone(), c.query_row(&format!("SELECT COUNT(*) FROM \"{}\"", n.replace('"', "\"\"")), [], |r| r.get(0))?))).collect()
}

/// 쓰는 쪽이 살아 있어도 한 순간의 사본. 줄 수도 같은 읽기 거래 안에서 센다 — 그 사이 늘어난 줄 때문에 어긋나지 않게.
fn copy(src: &Path, dst: &Path) -> Res<Counts> {
    let run = || -> rusqlite::Result<Counts> {
        let a = Connection::open_with_flags(src, OpenFlags::SQLITE_OPEN_READ_WRITE)?;      // 없는 원장을 새로 만들지 않는다
        a.busy_timeout(Duration::from_secs(10))?;
        a.execute_batch("BEGIN")?;
        let n = counts(&a)?;
        let mut b = Connection::open(dst)?;
        Backup::new(&a, &mut b)?.run_to_completion(i32::MAX, Duration::from_millis(250), None)?;
        b.query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(()))?;                      // .db 한 파일로 완결
        Ok(n)
    };
    run().map_err(|e| format!("{}: {e}", src.display()))
}

fn tar(args: &[&str]) -> Res<()> {
    let o = Command::new("tar").args(args).env("COPYFILE_DISABLE", "1").output().map_err(|e| format!("tar: {e}"))?;      // 맥의 tar 가 ._ 파일을 끼워 넣지 않게
    if o.status.success() { Ok(()) } else { Err(format!("tar: {}", String::from_utf8_lossy(&o.stderr).trim())) }
}

/// 푼 사본이 온전하고 표마다 줄 수가 원장과 같은가.
pub fn check(dir: &Path, name: &str, want: &Counts) -> Res<String> {
    let e = |x: rusqlite::Error| format!("unpacked copy {name}: {x}");
    let c = Connection::open_with_flags(dir.join(name), OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(e)?;
    let ok: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(e)?;
    if ok != "ok" { return Err(format!("the unpacked copy is broken {name}: {ok}")) }
    let got = counts(&c).map_err(e)?;
    if got != *want { return Err(format!("the unpacked copy has another number of rows than the ledger {name}: {got:?} / ledger {want:?}")) }
    Ok(format!("{name} {} tables {} rows", got.len(), got.iter().map(|x| x.1).sum::<i64>()))
}

/// 줄 단위로 덧붙이는 기록은 마지막 온전한 줄까지만 — 적는 도중에 떠도 반쪽 줄이 남지 않게.
fn whole_lines(b: &[u8]) -> &[u8] { &b[..b.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1)] }

/// 폴더의 파일들 — 하나라도 못 읽으면 오류(빠진 채로 '백업됨' 이 되지 않게).
fn list(d: &Path) -> Res<Vec<PathBuf>> { fs::read_dir(d).and_then(|l| l.map(|e| Ok(e?.path())).collect()).map_err(|e| format!("{}: {e}", d.display())) }

pub fn daily(data: &Path, dest: &Path, now: f64) -> Res<String> {
    let io = |p: &Path| { let p = p.display().to_string(); move |e: std::io::Error| format!("{p}: {e}") };
    let day = iso_naive(((now + 9.0 * 3600.0) * 1e6) as i64)[..10].to_string();
    let tmp = Tmp(std::env::temp_dir().join(format!("at-jobs-backup-{}", std::process::id())));
    let (inn, back) = (tmp.0.join("in"), tmp.0.join("back"));
    for d in [&inn.join("manual"), &inn.join("equity_paper"), &back, &dest.to_path_buf()] { fs::create_dir_all(d).map_err(io(d))? }

    // 지갑 먼저, 원장 나중: 원장 안의 지갑 사본이 더 새것이라 되살리면 늘 원장과 맞는 지갑이 뽑힌다(ledger.rs state). 거꾸로면 그 사이의 거래가 지갑에만 있다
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
    let mut kept: Vec<(String, u64)> = vec![];      // (파일, 바이트)
    let mut dirs: Vec<PathBuf> = list(data)?.into_iter().filter(|p| p.is_dir() && p.file_name().is_some_and(|n| { let n = n.to_string_lossy(); n.starts_with("live_judge") || LOGS.contains(&&*n) })).collect();
    dirs.sort();
    let mut left = vec![];      // 담지 않은 하위 폴더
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

    // 묶음을 다시 풀어 확인한 뒤에야 제자리에 둔다 — 못 여는 백업을 '있음' 으로 보이지 않는다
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
    if out.exists() {      // 같은 날의 앞 사본은 뜬 시각을 이름에 붙여 남긴다
        let at = fs::metadata(&out).and_then(|m| m.modified()).map_err(io(&out))?.duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs_f64();
        let hms: String = iso_naive(((at + 9.0 * 3600.0) * 1e6) as i64)[11..19].replace(':', "");
        fs::rename(&out, dest.join(format!("{day}-{hms}.tar.gz"))).map_err(io(&out))?;
    }
    fs::rename(&part.0, &out).map_err(io(&out))?;

    let day_file = |p: &PathBuf| p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".tar.gz")).is_some_and(|n| n.len() == 10 && n.bytes().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == b'-' } else { c.is_ascii_digit() }));
    let early = |p: &PathBuf| p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".tar.gz")).is_some_and(|n| n.len() == 17 && n.starts_with("20") && n.bytes().enumerate().all(|(i, c)| if [4, 7, 10].contains(&i) { c == b'-' } else { c.is_ascii_digit() }));
    let here = list(dest)?;
    let (mut days, mut extra): (Vec<&PathBuf>, Vec<&PathBuf>) = (here.iter().filter(|p| day_file(p)).collect(), here.iter().filter(|p| early(p)).collect());
    for l in [&mut days, &mut extra] { l.sort(); for old in &l[..l.len().saturating_sub(KEEP)] { fs::remove_file(old).map_err(io(old))? } }
    Ok(format!("backup OK → {} ({:.1} MB) · unpacked and checked: {}", out.display(), fs::metadata(&out).map_err(io(&out))?.len() as f64 / 1e6, said.join(" · ")))
}

/// 만들다 만 묶음 파일(제자리로 옮겨졌으면 이미 없다).
struct Tmp2(PathBuf);
impl Drop for Tmp2 { fn drop(&mut self) { fs::remove_file(&self.0).ok(); } }      // 옮긴 뒤에는 원래 없다
