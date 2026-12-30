//! 전략마다 재생을 돌린다(한꺼번에) → <raw>/<전략>.json · eq_<주식>.json.
//! 이어 돌리기: 작업 폴더(state/<전략>/data = 장부·지갑)를 남기고 시작일·코드·설정이 같으면 지난 끝부터 새 구간만 — 라이브 재시작과 같은 복원 경로다.
//! shortcut: 과거 시세를 고친 것은 모른다 — 자료를 고쳤으면 --full.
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

/// 김프 이체 구간을 받고 다시 도는 횟수의 상한. 넘기면 남은 구간 수를 결과에 적는다(unsettled).
pub const ROUNDS: usize = 6;
/// jobs = 자료를 받는 프로그램(없으면 지금 코드로 빌드한 at-jobs — 시험이 가짜를 넣는 자리).
pub struct Job<'a> { pub root: &'a Path, pub data: &'a Path, pub raw: &'a Path, pub bot: &'a Path, pub start: &'a str, pub eq_start: &'a str, pub end: &'a str, pub full: bool, pub fetch: bool, pub jobs: Option<&'a Path>, pub minute_end: Option<i64>, pub store_end: Option<i64>, pub code: &'a str }

/// 지금 코드로 빌드한 실행 파일. cargo 는 바뀐 것이 없어도 target/release/<이름> 을 지웠다 다시 놓는다 → 내용이 바뀐 때만 갈아 끼운 사본을 쓴다.
pub fn build(root: &Path, name: &str) -> Res<PathBuf> {
    run(crate::cargo(root).args(["build", "--release", "-q", "-p", name]))?;
    let (src, dst) = (root.join("rust/target/release").join(name), root.join("rust/target/stable").join(name));
    let io = |e: std::io::Error| format!("{name}: {e}");
    std::fs::create_dir_all(root.join("rust/target/stable")).map_err(io)?;
    let new = std::fs::read(&src).map_err(io)?;
    if std::fs::read(&dst).ok().as_ref() != Some(&new) { let tmp = dst.with_extension("tmp"); std::fs::copy(&src, &tmp).map_err(io)?; std::fs::rename(&tmp, &dst).map_err(io)? }
    Ok(dst)
}

/// 재생하는 코드(at-bot 과 그것이 쓰는 크레이트)와 전략 파일(strategies/, 없을 수 있다)과 설정의 해시 — 바뀌면 이어 돌리기 대신 처음부터(지난 구간 거래도 달라졌을 수 있다).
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
        let top = d.parent() == Some(&rust);                       // 크레이트 바로 밑은 Cargo.toml 만(시험은 결과를 안 바꾼다)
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

/// [a, z) 의 명세를 만들고(입력 검사도 여기서 돈다) 재생한다. 명세 파일은 남기지 않는다.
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
    std::fs::remove_file(&f).ok();      // 남아도 다음 번이 덮는다
    r
}

fn ledger_trades(f: &Path) -> Res<Vec<Value>> {
    let db = |e: rusqlite::Error| format!("{}: {e}", f.display());
    let c = rusqlite::Connection::open_with_flags(f, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(db)?;      // WAL 이라 읽기 전용으로는 못 여는 때가 있다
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

/// 코인 전략 하나.
fn coin(j: &Job, s: &str, cfg: &Value) -> Res<String> {
    let kind = at_engines::registry::find(s).and_then(|x| x.feed);
    let minute = kind.is_some_and(Feed::minutes);
    let day = |d: &str| parse_iso(&format!("{d}T00:00:00"));
    let end = day(j.end)?.min(j.minute_end.filter(|_| minute).unwrap_or(i64::MAX)).min(j.store_end.filter(|_| feed::stored(s)).unwrap_or(i64::MAX));
    let states = j.raw.join("state");
    let (wd, mark, res, bak) = (states.join(s), states.join(format!("{s}.json")), j.raw.join(format!("{s}.json")), states.join(format!("{s}.bak")));
    let key = json!({"start": j.start, "code": j.code});
    let meta = read_json(&mark).unwrap_or(Value::Null);                                   // 없음·반쯤 쓰인 파일 = 처음부터
    let resume = !j.full && meta["key"] == key && wd.is_dir() && res.exists();
    let from = if resume { parse_iso(meta["end"].as_str().unwrap_or(""))? } else { day(j.start)? };
    if resume && end <= from { return Ok("no new span".into()) }
    let io = |e: std::io::Error| format!("{s}: {e}");
    std::fs::create_dir_all(&states).map_err(io)?;
    match std::fs::remove_file(&mark) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)), _ => {} }      // 도중에 죽으면 다음엔 처음부터(반쯤 진행된 폴더를 이어 쓰지 않게)
    if !resume { clear(&wd)? }
    std::fs::create_dir_all(wd.join("data")).map_err(io)?;
    clear(&bak)?;
    copy_dir(&wd, &bak).map_err(io)?;
    let out = states.join(format!("{s}.jsonl"));
    let one = || -> Res<(Vec<Value>, Value)> {
        // 이어 돌릴 때 엔진 자본에 장부의 거래를 모두 센다(운영 값 = 격리한 날부터 → 그 앞 거래가 빠진다)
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
    if kind == Some(Feed::KrwPair) {      // 재조정 이체 구간은 1분봉으로(봇처럼 분 단위 처리) — 구간을 받으면 거래 시점이 바뀌어 새 구간이 생길 수 있다 → 빈 구간이 없어질 때까지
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
            holes = feed::kimp_holes(j.data, &trades, &coins)?;      // 다시 돈 뒤의 거래로 다시 본다 — 마지막 회차 뒤에도
        }
        left = holes.len();
        if left > 0 && note.is_empty() { note = format!(" · ⚠️ {left} kimp transfer windows still have no 1-minute bars after {ROUNDS} fetches — estimated on 1-hour bars, old trades may change in the next settlement") }
    }
    clear(&bak)?;
    let n = trades.len();
    replace(&res, &json!({"trades": trades, "open": last["open"], "open_rows": last["open_rows"], "end": iso_utc(end), "minute_guard": minute, "resumed_from": iso_utc(from), "unsettled": left}).to_string())?;
    replace(&mark, &json!({"key": key, "end": iso_utc(end)}).to_string())?;
    Ok(format!("trades {n}{}{note}", if resume { " · resumed" } else { "" }))
}

/// 주식 전략 하나 — 하루 계산이라 늘 새 지갑으로 처음부터.
/// 일봉이 배당 조정가라 값 안에 배당이 이미 들어 있다 → 배당 현금을 또 넣지 않는다(모의매매는 그날의 실제 가격으로 사고팔아 현금으로 받는다).
fn stock(j: &Job, k: &str, cfg: &Value) -> Res<String> {
    let size = wallet(cfg, k)?;
    let day = |d: &str| parse_iso(&format!("{d}T00:00:00"));
    let out = j.raw.join(format!("eq_{k}.json"));
    replay(j, k, day(j.eq_start)?, day(j.end)?, &out, None, |v| { v["pay_dividends"] = json!(false); v["initial_capital"] = json!(size) })?;
    Ok(String::new())
}

/// 전략마다 스레드 하나. 하나 끝날 때마다 한 줄, 30초마다 도는 것 목록(stderr) — 12-21: 진행률이 없어 시간 제한에 걸린 결산이 어디까지 왔는지 몰랐다.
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
