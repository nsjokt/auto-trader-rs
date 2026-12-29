//! Pine 파일 묶음을 하나씩 바꾸고 · 빌드하고 · 봉에 돌려 표로 낸다(at-lab pine-survey). TradingView 의 거래 수·순이익이 있으면 견준다.
//! 원문은 자료다: 변환기가 만든 글만 빌드하고, 그 안에는 파일·통신·명령을 부르는 이름이 없다(실행 바탕 at_pine::{rt,ta,broker} 만 쓴다).
use crate::Res;
use at_pine::convert::convert;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// from = 원문 폴더, bars = 봉 폴더(at_pine::drive), gt = TradingView 결과 목록, work = 임시 폴더, only = 이름에 이것이 든 것만.
pub struct Ask { pub from: PathBuf, pub out: PathBuf, pub bars: PathBuf, pub gt: Option<PathBuf>, pub work: PathBuf, pub root: PathBuf, pub workers: usize, pub only: String }
/// 표의 한 줄. state = 원문 아님 · 거부 · 빌드 실패 · 멈춤 · 돌았음 · 일치 · 다름.
#[derive(Clone, Debug, Default)]
pub struct Row { pub file: String, pub pine: String, pub kind: &'static str, pub state: &'static str, pub why: String, pub got: HashMap<String, f64>, pub tv: Option<(f64, Option<f64>)>, pub dropped: usize }
/// 기본 구간 = TradingView 결과가 있는 전략들과 같은 차트(BINANCE:BTCUSDT 30분, 2025-01-01 부터).
const CHART: [&str; 7] = ["BINANCE:BTCUSDT", "30", "1735689600000", "1790924400000", "0.01", "0.00001", ""];
const MAIN: &str = "#![forbid(unsafe_code)]\n#[path = \"it.rs\"]\nmod it;\nfn main() { at_pine::drive::main(|s, tf, f| Ok(it::Pine::new(s, tf, f, it::Inputs::default()))) }\n";

/// 끝까지 기다리되 때를 넘기면 죽인다 → (성공, 화면에 쓴 글). 글은 파일로 받아 읽는다(파이프가 차서 서로 기다리는 일이 없다).
fn run(c: &mut Command, log: &Path, secs: u64) -> Res<(bool, String)> {
    let e = |x: std::io::Error| format!("{}: {x}", log.display());
    let f = std::fs::File::create(log).map_err(e)?;
    let mut p = c.stdin(Stdio::null()).stderr(f.try_clone().map_err(e)?).stdout(f).spawn().map_err(e)?;
    let t = Instant::now();
    loop {
        if let Some(s) = p.try_wait().map_err(e)? { return Ok((s.success(), String::from_utf8_lossy(&std::fs::read(log).map_err(e)?).into_owned())) }
        if t.elapsed() > Duration::from_secs(secs) { p.kill().map_err(e)?; p.wait().map_err(e)?; return Ok((false, format!("{secs}초를 넘김"))) }
        std::thread::sleep(Duration::from_millis(20));
    }
}
/// 변환한 글을 실행 파일로. at_pine 은 이 도구와 함께 빌드된 것을 쓴다.
pub fn build(root: &Path, code: &str, dir: &Path) -> Res<Result<PathBuf, String>> {
    let lib = root.join("rust/target/release/libat_pine.rlib");
    if !lib.exists() { return Err(format!("{} 이 없음 — cargo build --release -p at-pine", lib.display())) }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    at_ops::replace(&dir.join("it.rs"), code)?;
    at_ops::replace(&dir.join("main.rs"), MAIN)?;
    let bin = dir.join("it");
    let (ok, log) = run(Command::new("rustc").env("PATH", at_ops::path_with_cargo()).args(["--edition", "2021", "-C", "opt-level=2", "--extern"]).arg(format!("at_pine={}", lib.display())).arg("-o").arg(&bin).arg(dir.join("main.rs")), &dir.join("build.log"), 300)?;
    if !ok || !bin.exists() { return Ok(Err(log.lines().filter(|l| l.starts_with("error")).take(3).collect::<Vec<_>>().join(" / "))) }
    Ok(Ok(bin))
}
fn iso_ms(s: &str) -> Res<f64> { at_pine::rt::date_text(&s.replace("+00:00", "")).ok_or_else(|| format!("못 읽는 시각 {s:?}")) }

fn one(a: &Ask, f: &Path, gt: Option<&Value>, k: usize) -> Res<Row> {
    let src = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
    let src = String::from_utf8_lossy(&src).into_owned();
    let mut r = Row { file: f.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()), ..Default::default() };
    let word = |w: &str| src.lines().any(|l| l.trim_start().starts_with(w));
    r.kind = if word("strategy(") { "strategy" } else if word("library(") { "library" } else { "indicator" };
    if let Some(g) = gt { r.tv = Some((g["trades"]["tv"].as_f64().ok_or("gt 에 거래 수 없음")?, g["trades"]["tv_net_profit"].as_f64())) }
    // 비공개 스크립트의 설정 토막(##root(…))은 Pine 이 아니다 — 변환기가 모자란 것과 섞지 않는다
    if src.contains("##input(") || src.contains("##root(") || src.contains("\"isTVScript\"") { r.state = "원문 아님"; r.why = "TradingView 가 비공개 스크립트에 주는 설정 토막".into(); return Ok(r) }
    let o = match convert(&src, "x.pine") { Ok(o) => o, Err(v) => { r.state = "rejected"; r.why = v.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(" / "); return Ok(r) } };
    (r.pine, r.dropped) = (format!("v{}", o.version), o.dropped.len());
    let dir = a.work.join(format!("w{k}"));
    let bin = match build(&a.root, &o.code, &dir)? { Ok(b) => b, Err(e) => { r.state = "빌드 실패"; r.why = e; return Ok(r) } };
    let mut c = Command::new(bin);
    c.arg(&a.bars).args(&CHART[..2]);
    let (from, to) = match gt { Some(g) => (iso_ms(g["data"]["from"].as_str().ok_or("gt 에 from 없음")?)?, iso_ms(g["data"]["to"].as_str().ok_or("gt 에 to 없음")?)?), None => (CHART[2].parse().expect("상수"), CHART[3].parse().expect("상수")) };
    c.args([from.to_string(), to.to_string()]).args(&CHART[4..6]);
    for s in gt.and_then(|g| g["data"]["security"].as_array()).into_iter().flatten() { if s["symbol"] == CHART[0] { c.arg("--cut").arg(format!("{},{},{}", s["timeframe"].as_str().filter(|x| !x.is_empty()).ok_or("gt 의 security 에 timeframe 없음")?, iso_ms(s["from"].as_str().unwrap_or(""))?, iso_ms(s["to"].as_str().unwrap_or(""))?)); } }
    c.arg("--trades").arg(dir.join("trades.csv"));
    let (ok, log) = run(&mut c, &dir.join("run.log"), 120)?;
    std::fs::remove_file(dir.join("it")).map_err(|e| e.to_string())?;      // 실행 파일 수백 개가 쌓이지 않게
    if !ok { r.state = "stopped"; r.why = log.lines().next().unwrap_or("").trim_start_matches("멈춤: ").to_string(); return Ok(r) }
    r.got = log.split_whitespace().filter_map(|w| w.split_once('=')).map(|(k, v)| v.parse().map(|v| (k.to_string(), v)).map_err(|_| format!("{}: 못 읽는 결과 {log:?}", r.file))).collect::<Res<_>>()?;
    r.state = "돌았음";
    if let Some((n, Some(net))) = r.tv {
        let (g, t) = (r.got["net"], r.got["closed"] + r.got["open"]);
        r.state = if same((g, r.got["closed"], r.got["open"]), (net, n)) { "일치" } else { "differs" };
        if r.state == "differs" { r.why = format!("순이익 {g:.2} · TV {net:.2} · 거래 {t} · TV {n}") }
    }
    Ok(r)
}
/// 같은 결과인가: 순이익이 2%(작으면 1.0) 안이고 거래 수도 하나 안. TV 의 거래 수에는 끝에 열린 것이 들기도 빠지기도 한다. 순이익만 보면 0 근처에서 5거래와 32거래가 같다고 나온다.
pub fn same((net, closed, open): (f64, f64, f64), (tv, n): (f64, f64)) -> bool {
    (net - tv).abs() <= (0.02 * tv.abs()).max(1.0) && ((closed - n).abs() <= 1.0 || (closed + open - n).abs() <= 1.0)
}
fn csv(s: &str) -> String { if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"").replace('\n', " ")) } else { s.into() } }

/// 폴더의 .pine 전부 → 표(csv) → 상태·까닭별 개수. 하나가 잘못돼도 나머지를 돈다(그 줄에 까닭), 도구 자체의 실패는 멈춘다.
pub fn go(a: &Ask) -> Res<String> {
    let gt: HashMap<String, Value> = match &a.gt { None => HashMap::new(), Some(p) => {
        let v: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?).map_err(|e| format!("{}: {e}", p.display()))?;
        v.into_iter().map(|x| Ok((format!("{}.pine", x["id"].as_str().ok_or("gt 에 id 없음")?.replace(';', "_")), x))).collect::<Res<_>>()?
    } };
    let all = at_ops::ls(&a.from)?;
    let mut files: Vec<PathBuf> = all.iter().filter(|f| f.extension().is_some_and(|x| x == "pine") && f.to_string_lossy().contains(&a.only)).cloned().collect();
    files.sort();
    if files.is_empty() { return Err(format!("{}: .pine 이 없음", a.from.display())) }
    if a.gt.is_some() { files.retain(|f| gt.contains_key(&*f.file_name().unwrap_or_default().to_string_lossy())) }
    let (next, rows, bad) = (AtomicUsize::new(0), Mutex::new(vec![]), Mutex::new(vec![]));
    std::thread::scope(|s| for w in 0..a.workers.max(1) { let (next, rows, bad, files, gt) = (&next, &rows, &bad, &files, &gt); s.spawn(move || loop {
        let i = next.fetch_add(1, Ordering::SeqCst);
        let Some(f) = files.get(i) else { return };
        match one(a, f, gt.get(&*f.file_name().unwrap_or_default().to_string_lossy()), w) { Ok(r) => rows.lock().expect("표").push(r), Err(e) => bad.lock().expect("표").push(format!("{}: {e}", f.display())) }
        if (i + 1) % 20 == 0 { eprintln!("{}/{}", i + 1, files.len()) }
    }); });
    let bad = bad.into_inner().expect("표");
    if let Some(b) = bad.first() { return Err(format!("도구 실패 {}개 — {b}", bad.len())) }
    let mut rows = rows.into_inner().expect("표");
    rows.sort_by(|a, b| a.file.cmp(&b.file));
    let g = |r: &Row, k: &str| r.got.get(k).map_or(String::new(), |x| x.to_string());
    let t: String = rows.iter().map(|r| format!("{},{},{},{},{},{},{},{},{},{},{},{},{}\n", csv(&r.file), r.pine, r.kind, r.state, csv(&r.why), r.dropped, g(r, "plots"), g(r, "live"), g(r, "closed"), g(r, "open"), g(r, "net"), r.tv.map_or(String::new(), |t| t.0.to_string()), r.tv.and_then(|t| t.1).map_or(String::new(), |t| t.to_string()))).collect();
    if let Some(d) = a.out.parent() { std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))? }
    at_ops::replace(&a.out, &format!("파일,판,종류,상태,까닭,버린 것,그림,값이 있는 그림,닫힌 거래,열린 거래,순이익,TV 거래,TV 순이익\n{t}"))?;
    let mut by: BTreeMap<(&str, String), usize> = BTreeMap::new();
    for r in &rows { let w = r.why.split(" / ").next().unwrap_or(""); let w = w.split_once("줄: ").map_or(w, |x| x.1); *by.entry((r.state, if r.state == "differs" { String::new() } else { w.chars().take(70).collect() })).or_default() += 1 }
    let mut by: Vec<_> = by.into_iter().collect();
    by.sort_by_key(|x| (x.0 .0, std::cmp::Reverse(x.1)));
    let mut state: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &rows { *state.entry(r.state).or_default() += 1 }
    Ok(format!("{}\n폴더의 파일 {}개 중 .pine {}개 · {:?} → {}", by.iter().map(|((s, w), n)| format!("{n:>4} {s} {w}")).collect::<Vec<_>>().join("\n"), all.len(), rows.len(), state, a.out.display()))
}
