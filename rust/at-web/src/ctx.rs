//! The screen server's window on the outside (folders, clock, quote service, public addresses). Tests put their own in here.
use at_runtime::data::Res;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{ErrorKind::NotFound, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

pub struct Ctx {
    pub root: PathBuf,
    /// The quote service, e.g. "http://marketdata:8090"
    pub md: String,
    pub now: Box<dyn Fn() -> f64 + Send + Sync>,
    /// Hours since the machine started. The file does not exist on a Mac → None when unknown. Tests set it (one failed only on a CI machine just started, 12-28).
    pub up: fn() -> Option<f64>,
    /// (address, time limit in s) → answer. The error text goes to the screen as it is.
    pub web: Box<dyn Fn(&str, u32) -> Res<Value> + Send + Sync>,
    pub token: String,
    pub fred_key: String,
    pub read_only: bool,
    /// Child programs: the scheduled jobs (at-jobs in our own folder) · claude and its model (empty = not connected) · how long to wait for an answer.
    pub jobs: PathBuf,
    pub claude: PathBuf,
    pub model: String,
    pub child_limit: Duration,
    pub memo: Memo,
}

impl Ctx {
    pub fn new(root: PathBuf, md: String) -> Self {
        let env = |k: &str| std::env::var(k).unwrap_or_default().trim().to_string();
        Ctx { root, md, now: Box::new(at_runtime::ledger::now_s), up: || std::fs::read_to_string("/proc/uptime").ok().and_then(|t| t.split(' ').next()?.parse::<f64>().ok()).map(|s| s / 3600.0), web: Box::new(curl), token: env("CONTROL_TOKEN"), fred_key: env("FRED_API_KEY"), read_only: true, memo: Memo::default(),
            // If it does not know where it is only the name remains → it shows as 'cannot start the program' when a report is asked for
            jobs: std::env::current_exe().unwrap_or_default().with_file_name("at-jobs"), claude: "claude".into(), model: env("LLM_MODEL"), child_limit: Duration::from_secs(120) }
    }
    pub fn now(&self) -> f64 { (self.now)() }
    /// `back` seconds before now (UTC) — in the ledger's notation.
    pub fn ago(&self, back: f64) -> String { stamp(self.now() - back) }

    pub fn md(&self, path: &str, secs: u32, q: &[(&str, &str)]) -> Res<Value> {
        let q: Vec<String> = q.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect();
        (self.web)(&format!("{}{path}?{}", self.md, q.join("&")), secs).map_err(|e| format!("market data service: {e}"))
    }
    pub fn price(&self, inst: &str) -> Res<f64> { self.md("/price", 5, &[("inst_id", inst)])?["px"].as_f64().filter(|p| *p > 0.0).ok_or_else(|| format!("market data service: {inst} has an odd price")) }
}

/// Seconds → 2026-12-26T01:02:03
pub fn stamp(t: f64) -> String { at_runtime::replay::iso_naive((t.floor() as i64) * 1_000_000)[..19].into() }

pub fn enc(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }

/// The address goes in on stdin, not as an argument — FRED addresses hold a key, and arguments show in the process list.
fn curl(url: &str, secs: u32) -> Res<Value> {
    if url.contains(['"', '\\', '\n']) { return Err("a character that cannot go into an address".into()) }
    let mut p = Command::new("curl").args(["-sS", "-g", "--fail", "--connect-timeout", "3", "-m", &secs.to_string(), "--max-filesize", "8388608", "-A", "generic-client", "-K", "-"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|_| "could not start curl")?;
    let sent = p.stdin.take().map(|mut i| i.write_all(format!("url = \"{url}\"\n").as_bytes()));
    let o = p.wait_with_output().map_err(|_| "curl did not end")?;
    if !o.status.success() || !matches!(sent, Some(Ok(()))) {
        eprintln!("no answer: {}", String::from_utf8_lossy(&o.stderr).trim());
        return Err(match o.status.code() { Some(22) => "rejected or failed".into(), Some(28) => "no answer in time".into(), c => format!("no answer (curl {})", c.unwrap_or(-1)) });
    }
    serde_json::from_slice(&o.stdout).map_err(|_| "the answer is not JSON".into())
}

fn lost(p: &Path, e: impl std::fmt::Display) -> String { eprintln!("{}: {e}", p.display()); format!("could not read {}", name(p)) }      // the screen gets the name only
/// None when there is no file. One that is there but unreadable or broken is an error — not 'none'.
pub fn json_file(p: &Path) -> Res<Option<Value>> {
    match std::fs::read(p) { Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| lost(p, e)), Err(e) if e.kind() == NotFound => Ok(None), Err(e) => Err(lost(p, e)) }
}
/// Leaves a field empty when it could not be read and writes the reason to out[key] — so that one failure does not switch off the rest.
pub fn told<T>(out: &mut Value, key: &str, r: Res<T>) -> Option<T> { r.map_err(|e| out[key] = json!(e)).ok() }

/// Operating config. The raw error holds a path.
pub fn config(cx: &Ctx) -> Res<Value> { at_runtime::yaml::config(&cx.root.join("config.yaml")).map_err(|e| { eprintln!("config: {e}"); "could not read the config (config.yaml)".into() }) }

/// Files of a folder whose name ends with suffix, by name. Only a folder that does not exist yet is an empty list.
pub fn files(dir: &Path, suffix: &str) -> Res<Vec<PathBuf>> {
    let l = match std::fs::read_dir(dir) { Ok(l) => l, Err(e) if e.kind() == NotFound => return Ok(vec![]), Err(e) => return Err(lost(dir, e)) };
    let mut v = l.map(|e| e.map(|e| e.path())).collect::<Result<Vec<PathBuf>, _>>().map_err(|e| lost(dir, e))?;
    v.retain(|p| name(p).ends_with(suffix));
    v.sort();
    Ok(v)
}
pub fn name(p: &Path) -> &str { p.file_name().and_then(|n| n.to_str()).unwrap_or("") }

type Kept = Option<(f64, Res<Value>)>;
/// Remembers answers. Asked by many at once, the same thing is made only once. Different ones do not wait for each other.
#[derive(Default)]
pub struct Memo { slots: Mutex<HashMap<String, (f64, Arc<Mutex<Kept>>)>> }
const MEMO_MAX: usize = 256;      // every chosen value is remembered apart — the longest unused is forgotten first

fn hold<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl Memo {
    /// Drops what is remembered under names starting with this — called by whoever changed the contents. An old answer still being made does not reach later requests either.
    pub fn forget(&self, head: &str) { hold(&self.slots).retain(|k, _| !k.starts_with(head)) }
    pub fn get(&self, cx: &Ctx, key: &str, ttl: f64, make: impl FnOnce() -> Res<Value>) -> Res<Value> {
        let asked = cx.now();
        let slot = {
            let mut s = hold(&self.slots);
            let slot = { let e = s.entry(key.into()).or_default(); e.0 = asked; e.1.clone() };
            if s.len() > MEMO_MAX { if let Some(k) = s.iter().min_by(|a, b| a.1.0.total_cmp(&b.1.0)).map(|x| x.0.clone()) { s.remove(&k); } }
            slot
        };
        let mut kept = hold(&slot);
        if let Some((at, v)) = &*kept {
            // A failure is not remembered. But one that happened while waiting is shared — if the requests in the queue waited for the timeout one after another, there would be no worker threads left
            let good = if v.is_ok() { (0.0..ttl).contains(&(cx.now() - at)) } else { *at > asked };
            if good { return v.clone() }
        }
        let v = make();
        *kept = Some((cx.now(), v.clone()));
        v
    }
}

/// Splits the work over six threads and returns it in order — so that with the quotes down it is not held for symbols × time limit.
pub fn each<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let (next, out) = (AtomicUsize::new(0), Mutex::new(vec![]));
    std::thread::scope(|s| for _ in 0..items.len().min(6) {
        s.spawn(|| while let Some((i, x)) = { let i = next.fetch_add(1, SeqCst); items.get(i).map(|x| (i, x)) } { let r = f(x); hold(&out).push((i, r)) });
    });
    let mut v = out.into_inner().unwrap_or_else(|e| e.into_inner());
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}
