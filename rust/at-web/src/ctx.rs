//! 화면 서버가 바깥(폴더·시계·시세 서비스·공개 주소)을 보는 창. 시험은 여기를 바꿔 끼운다.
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
    /// 시세 서비스, 예 "http://marketdata:8090"
    pub md: String,
    pub now: Box<dyn Fn() -> f64 + Send + Sync>,
    /// 기계가 켜진 지 몇 시간. 맥에는 없는 파일이다 → 모르면 None. 시험은 정해 준다(방금 켜진 CI 기계에서만 깨졌다, 12-28).
    pub up: fn() -> Option<f64>,
    /// (주소, 제한 초) → 답. 오류 글은 화면에 그대로 나간다.
    pub web: Box<dyn Fn(&str, u32) -> Res<Value> + Send + Sync>,
    pub token: String,
    pub fred_key: String,
    pub read_only: bool,
    /// 자식 프로그램: 예약 작업(우리와 같은 폴더의 at-jobs) · claude 와 그 모델(빈 글자 = 연결 안 함) · 답을 기다리는 시간.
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
            // 자기 자리를 모르면 이름만 남는다 → 보고를 시킬 때 '프로그램을 못 띄움'으로 드러난다
            jobs: std::env::current_exe().unwrap_or_default().with_file_name("at-jobs"), claude: "claude".into(), model: env("LLM_MODEL"), child_limit: Duration::from_secs(120) }
    }
    pub fn now(&self) -> f64 { (self.now)() }
    /// 지금(UTC)에서 back 초 전 — 원장의 시각 표기.
    pub fn ago(&self, back: f64) -> String { stamp(self.now() - back) }

    pub fn md(&self, path: &str, secs: u32, q: &[(&str, &str)]) -> Res<Value> {
        let q: Vec<String> = q.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect();
        (self.web)(&format!("{}{path}?{}", self.md, q.join("&")), secs).map_err(|e| format!("market data service: {e}"))
    }
    pub fn price(&self, inst: &str) -> Res<f64> { self.md("/price", 5, &[("inst_id", inst)])?["px"].as_f64().filter(|p| *p > 0.0).ok_or_else(|| format!("market data service: {inst} has an odd price")) }
}

/// 초 → 2026-12-26T01:02:03
pub fn stamp(t: f64) -> String { at_runtime::replay::iso_naive((t.floor() as i64) * 1_000_000)[..19].into() }

pub fn enc(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }

/// 주소를 인자가 아니라 표준 입력으로 준다 — FRED 주소에는 키가 들어 있고 인자는 프로세스 목록에 보인다.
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
/// 없으면 None. 있는데 못 읽거나 깨졌으면 오류 — '없음'이 아니다.
pub fn json_file(p: &Path) -> Res<Option<Value>> {
    match std::fs::read(p) { Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| lost(p, e)), Err(e) if e.kind() == NotFound => Ok(None), Err(e) => Err(lost(p, e)) }
}
/// 못 읽은 칸은 비우고 까닭을 out[key] 에 적는다 — 한 칸의 실패가 나머지를 끄지 않게.
pub fn told<T>(out: &mut Value, key: &str, r: Res<T>) -> Option<T> { r.map_err(|e| out[key] = json!(e)).ok() }

/// Operating config. The raw error holds a path.
pub fn config(cx: &Ctx) -> Res<Value> { at_runtime::yaml::config(&cx.root.join("config.yaml")).map_err(|e| { eprintln!("config: {e}"); "could not read the config (config.yaml)".into() }) }

/// 폴더에서 이름이 suffix 로 끝나는 파일, 이름순. 아직 없는 폴더만 빈 목록이다.
pub fn files(dir: &Path, suffix: &str) -> Res<Vec<PathBuf>> {
    let l = match std::fs::read_dir(dir) { Ok(l) => l, Err(e) if e.kind() == NotFound => return Ok(vec![]), Err(e) => return Err(lost(dir, e)) };
    let mut v = l.map(|e| e.map(|e| e.path())).collect::<Result<Vec<PathBuf>, _>>().map_err(|e| lost(dir, e))?;
    v.retain(|p| name(p).ends_with(suffix));
    v.sort();
    Ok(v)
}
pub fn name(p: &Path) -> &str { p.file_name().and_then(|n| n.to_str()).unwrap_or("") }

type Kept = Option<(f64, Res<Value>)>;
/// 답 기억. 같은 것을 여럿이 물어도 한 번만 만든다. 서로 다른 것은 기다리지 않는다.
#[derive(Default)]
pub struct Memo { slots: Mutex<HashMap<String, (f64, Arc<Mutex<Kept>>)>> }
const MEMO_MAX: usize = 256;      // 고른 값마다 따로 기억한다 — 오래 안 쓴 것부터 잊는다

fn hold<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl Memo {
    /// 이 글자로 시작하는 기억을 버린다 — 내용을 바꾼 쪽이 부른다. 지금 만들고 있던 옛 답도 뒤에 온 요청에는 가지 않는다.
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
            // 실패는 기억하지 않는다. 다만 기다리는 사이에 난 실패는 함께 받는다 — 줄 선 요청이 차례로 시간 초과를 기다리면 일하는 스레드가 바닥난다
            let good = if v.is_ok() { (0.0..ttl).contains(&(cx.now() - at)) } else { *at > asked };
            if good { return v.clone() }
        }
        let v = make();
        *kept = Some((cx.now(), v.clone()));
        v
    }
}

/// 여섯 스레드로 나눠 하고 순서대로 돌려준다 — 시세가 멈췄을 때 종목 수 × 제한 시간만큼 붙잡히지 않게.
pub fn each<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let (next, out) = (AtomicUsize::new(0), Mutex::new(vec![]));
    std::thread::scope(|s| for _ in 0..items.len().min(6) {
        s.spawn(|| while let Some((i, x)) = { let i = next.fetch_add(1, SeqCst); items.get(i).map(|x| (i, x)) } { let r = f(x); hold(&out).push((i, r)) });
    });
    let mut v = out.into_inner().unwrap_or_else(|e| e.into_inner());
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}
