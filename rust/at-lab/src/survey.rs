//! Converts a set of Pine files one by one, builds them, runs them on bars and makes a table (at-lab pine-survey). Where TradingView's trade count and net profit are known they are compared.
//! The sources are data: only text made by the converter is built, and it holds no name that calls files, network or commands (it uses only the runtime at_pine::{rt,ta,broker}).
use crate::Res;
use at_pine::convert::convert;
use at_pine::plugins::run;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// from = folder of sources, bars = folder of bars (at_pine::drive), gt = list of TradingView results, work = temp folder, only = only names that contain this.
pub struct Ask { pub from: PathBuf, pub out: PathBuf, pub bars: PathBuf, pub gt: Option<PathBuf>, pub work: PathBuf, pub root: PathBuf, pub workers: usize, pub only: String }
/// One line of the table. state = not the source · rejected · build failed · stopped · ran · same · differs.
#[derive(Clone, Debug, Default)]
pub struct Row { pub file: String, pub pine: String, pub kind: &'static str, pub state: &'static str, pub why: String, pub got: HashMap<String, f64>, pub tv: Option<(f64, Option<f64>)>, pub dropped: usize }
/// Default span = the same chart as the strategies with TradingView results (BINANCE:BTCUSDT 30 minutes, from 2025-01-01).
const CHART: [&str; 7] = ["BINANCE:BTCUSDT", "30", "1735689600000", "1790924400000", "0.01", "0.00001", ""];
const MAIN: &str = "#![forbid(unsafe_code)]\n#[path = \"it.rs\"]\nmod it;\nfn main() { at_pine::drive::main(|s, tf, f| Ok(it::Pine::new(s, tf, f, it::Inputs::default()))) }\n";

/// Converted text into an executable. at_pine is the one built together with this tool.
pub fn build(root: &Path, code: &str, dir: &Path) -> Res<Result<PathBuf, String>> {
    let lib = root.join("rust/target/release/libat_pine.rlib");
    if !lib.exists() { return Err(format!("no {} — cargo build --release -p at-pine", lib.display())) }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    at_ops::replace(&dir.join("it.rs"), code)?;
    at_ops::replace(&dir.join("main.rs"), MAIN)?;
    let bin = dir.join("it");
    let (code, log) = run(Command::new("rustc").env("PATH", at_ops::path_with_cargo()).args(["--edition", "2021", "-C", "opt-level=2", "--extern"]).arg(format!("at_pine={}", lib.display())).arg("-o").arg(&bin).arg(dir.join("main.rs")), &dir.join("build.log"), 300)?;
    if code != Some(0) || !bin.exists() { return Ok(Err(log.lines().filter(|l| l.starts_with("error")).take(3).collect::<Vec<_>>().join(" / "))) }
    Ok(Ok(bin))
}
fn iso_ms(s: &str) -> Res<f64> { at_pine::rt::date_text(&s.replace("+00:00", "")).ok_or_else(|| format!("unreadable time {s:?}")) }

fn one(a: &Ask, f: &Path, gt: Option<&Value>, k: usize) -> Res<Row> {
    let src = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
    let src = String::from_utf8_lossy(&src).into_owned();
    let mut r = Row { file: f.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()), ..Default::default() };
    let word = |w: &str| src.lines().any(|l| l.trim_start().starts_with(w));
    r.kind = if word("strategy(") { "strategy" } else if word("library(") { "library" } else { "indicator" };
    if let Some(g) = gt { r.tv = Some((g["trades"]["tv"].as_f64().ok_or("gt has no number of trades")?, g["trades"]["tv_net_profit"].as_f64())) }
    // the settings snippet of a private script (##root(…)) is not Pine — not mixed with what the converter cannot do
    if src.contains("##input(") || src.contains("##root(") || src.contains("\"isTVScript\"") { r.state = "not the source"; r.why = "the settings snippet TradingView gives for a private script".into(); return Ok(r) }
    let o = match convert(&src, "x.pine") { Ok(o) => o, Err(v) => { r.state = "rejected"; r.why = v.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(" / "); return Ok(r) } };
    (r.pine, r.dropped) = (format!("v{}", o.version), o.dropped.len());
    let dir = a.work.join(format!("w{k}"));
    let bin = match build(&a.root, &o.code, &dir)? { Ok(b) => b, Err(e) => { r.state = "build failed"; r.why = e; return Ok(r) } };
    let mut c = Command::new(bin);
    c.arg(&a.bars).args(&CHART[..2]);
    let (from, to) = match gt { Some(g) => (iso_ms(g["data"]["from"].as_str().ok_or("gt has no from")?)?, iso_ms(g["data"]["to"].as_str().ok_or("gt has no to")?)?), None => (CHART[2].parse().expect("constants"), CHART[3].parse().expect("constants")) };
    c.args([from.to_string(), to.to_string()]).args(&CHART[4..6]);
    for s in gt.and_then(|g| g["data"]["security"].as_array()).into_iter().flatten() { if s["symbol"] == CHART[0] { c.arg("--cut").arg(format!("{},{},{}", s["timeframe"].as_str().filter(|x| !x.is_empty()).ok_or("a security of gt has no timeframe")?, iso_ms(s["from"].as_str().unwrap_or(""))?, iso_ms(s["to"].as_str().unwrap_or(""))?)); } }
    c.arg("--trades").arg(dir.join("trades.csv"));
    let (code, log) = run(&mut c, &dir.join("run.log"), 120)?;
    std::fs::remove_file(dir.join("it")).map_err(|e| e.to_string())?;      // so that hundreds of executables do not pile up
    if code != Some(0) { r.state = "stopped"; r.why = log.lines().next().unwrap_or("").trim_start_matches("stopped: ").to_string(); return Ok(r) }
    r.got = log.split_whitespace().filter_map(|w| w.split_once('=')).map(|(k, v)| v.parse().map(|v| (k.to_string(), v)).map_err(|_| format!("{}: unreadable result {log:?}", r.file))).collect::<Res<_>>()?;
    r.state = "ran";
    if let Some((n, Some(net))) = r.tv {
        let (g, t) = (r.got["net"], r.got["closed"] + r.got["open"]);
        r.state = if same((g, r.got["closed"], r.got["open"]), (net, n)) { "same" } else { "differs" };
        if r.state == "differs" { r.why = format!("net profit {g:.2} · TV {net:.2} · trades {t} · TV {n}") }
    }
    Ok(r)
}
/// Is it the same result: net profit within 2 % (1.0 when small) and the trade count within one. TV's count sometimes includes the one still open and sometimes not. By net profit alone, 5 trades and 32 trades look the same near 0.
pub fn same((net, closed, open): (f64, f64, f64), (tv, n): (f64, f64)) -> bool {
    (net - tv).abs() <= (0.02 * tv.abs()).max(1.0) && ((closed - n).abs() <= 1.0 || (closed + open - n).abs() <= 1.0)
}
fn csv(s: &str) -> String { if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"").replace('\n', " ")) } else { s.into() } }

/// All .pine files of the folder → table (csv) → counts by state and reason. When one goes wrong the rest still run (the reason is in its line); a failure of the tool itself stops it.
pub fn go(a: &Ask) -> Res<String> {
    let gt: HashMap<String, Value> = match &a.gt { None => HashMap::new(), Some(p) => {
        let v: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?).map_err(|e| format!("{}: {e}", p.display()))?;
        v.into_iter().map(|x| Ok((format!("{}.pine", x["id"].as_str().ok_or("gt has no id")?.replace(';', "_")), x))).collect::<Res<_>>()?
    } };
    let all = at_ops::ls(&a.from)?;
    let mut files: Vec<PathBuf> = all.iter().filter(|f| f.extension().is_some_and(|x| x == "pine") && f.to_string_lossy().contains(&a.only)).cloned().collect();
    files.sort();
    if files.is_empty() { return Err(format!("{}: no .pine", a.from.display())) }
    if a.gt.is_some() { files.retain(|f| gt.contains_key(&*f.file_name().unwrap_or_default().to_string_lossy())) }
    let (next, rows, bad) = (AtomicUsize::new(0), Mutex::new(vec![]), Mutex::new(vec![]));
    std::thread::scope(|s| for w in 0..a.workers.max(1) { let (next, rows, bad, files, gt) = (&next, &rows, &bad, &files, &gt); s.spawn(move || loop {
        let i = next.fetch_add(1, Ordering::SeqCst);
        let Some(f) = files.get(i) else { return };
        match one(a, f, gt.get(&*f.file_name().unwrap_or_default().to_string_lossy()), w) { Ok(r) => rows.lock().expect("table").push(r), Err(e) => bad.lock().expect("table").push(format!("{}: {e}", f.display())) }
        if (i + 1) % 20 == 0 { eprintln!("{}/{}", i + 1, files.len()) }
    }); });
    let bad = bad.into_inner().expect("table");
    if let Some(b) = bad.first() { return Err(format!("{} tools failed — {b}", bad.len())) }
    let mut rows = rows.into_inner().expect("table");
    rows.sort_by(|a, b| a.file.cmp(&b.file));
    let g = |r: &Row, k: &str| r.got.get(k).map_or(String::new(), |x| x.to_string());
    let t: String = rows.iter().map(|r| format!("{},{},{},{},{},{},{},{},{},{},{},{},{}\n", csv(&r.file), r.pine, r.kind, r.state, csv(&r.why), r.dropped, g(r, "plots"), g(r, "live"), g(r, "closed"), g(r, "open"), g(r, "net"), r.tv.map_or(String::new(), |t| t.0.to_string()), r.tv.and_then(|t| t.1).map_or(String::new(), |t| t.to_string()))).collect();
    if let Some(d) = a.out.parent() { std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))? }
    at_ops::replace(&a.out, &format!("file,version,kind,state,why,dropped,plots,plots with values,closed trades,open trades,net profit,TV trades,TV net profit\n{t}"))?;
    let mut by: BTreeMap<(&str, String), usize> = BTreeMap::new();
    for r in &rows { let w = r.why.split(" / ").next().unwrap_or(""); let w = w.strip_prefix("line ").and_then(|x| x.split_once(": ")).map_or(w, |x| x.1); *by.entry((r.state, if r.state == "differs" { String::new() } else { w.chars().take(70).collect() })).or_default() += 1 }
    let mut by: Vec<_> = by.into_iter().collect();
    by.sort_by_key(|x| (x.0 .0, std::cmp::Reverse(x.1)));
    let mut state: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &rows { *state.entry(r.state).or_default() += 1 }
    Ok(format!("{}\nof {} files in the folder, .pine {} · {:?} → {}", by.iter().map(|((s, w), n)| format!("{n:>4} {s} {w}")).collect::<Vec<_>>().join("\n"), all.len(), rows.len(), state, a.out.display()))
}
