//! 알림 보내기 — 보관함(data/alert_outbox, 알림 하나 = 파일 하나)을 남긴 순서대로 디스코드 웹훅으로. 규칙·파일 형식 = core/alerts.py flush_outbox.
//! 보낸 뒤에 지운다: 그 사이에 죽거나 답을 못 받으면 한 번 더 간다(사라지는 것보다 낫다). 폴더의 `.lock` 을 쥔 쪽만 보낸다(Python 과 같은 flock).
//! shortcut: 디스코드만(텔레그램·슬랙은 키가 없다), 다른 메신저를 켤 때 더한다.
use at_runtime::replay::iso_naive;
use serde_json::{json, Value};
use std::fs::{self, File, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

pub type Res<T> = Result<T, String>;
const MAX: usize = 200;                             // 보관 상한 — 넘으면 새것을 안 받는다(먼저 온 장애 신호를 지킨다)
const MAX_AGE_S: f64 = 48.0 * 3600.0;               // 이보다 오래된 알림은 늦게 보내도 쓸모가 없다
const GAP: Duration = Duration::from_millis(500);   // 웹훅 한도(2초에 5건)
const STOP_AFTER: usize = 2;                        // 연속 이만큼 실패하면 장애 중으로 보고 멈춘다
const ON_TIME_S: f64 = 600.0;
const DESC_MAX: usize = 3900;                       // embed 본문 한도 4096자 — 넘으면 요청이 통째로 거절된다

/// 수준 → (머리말, 색, 실패하면 바로 한 번 더 보낼 급한 것인가)
fn level(s: &str) -> Option<(&'static str, u32, bool)> {
    Some(match s { "info" => ("ℹ️", 0x3498DB, false), "warning" => ("⚠️", 0xF1C40F, false), "error" => ("❌", 0xE74C3C, true), "emergency" => ("🚨🚨", 0x992D22, true), _ => return None })
}

/// 디스코드의 답. code 0 = 답을 못 받음(끊김·시간 초과 — 갔을 수도 있다).
#[derive(Clone, Default, Debug)]
pub struct Reply { pub code: u16, pub wait: Option<String>, pub body: String }
impl Reply {
    pub fn ok(&self) -> bool { matches!(self.code, 200 | 204) }
    /// 바로 다시 보내 볼 만하면 그 전에 기다릴 초.
    fn again(&self) -> Option<f64> {
        match self.code { 500.. => Some(0.5), 429 => Some(self.wait.as_ref().and_then(|w| w.parse().ok()).unwrap_or(1.0)).filter(|s| (0.0..=5.0).contains(s)), _ => None }
    }
}
pub type Post<'a> = &'a dyn Fn(&str, &str, &str) -> Reply;      // (보내는 이름, 수준, 글)

pub struct Discord { pub url: String }
impl Discord {
    pub fn from_env() -> Option<Discord> {
        let var = |k| std::env::var(k).unwrap_or_default();
        let on = match var("NOTIFY_CHANNELS").as_str() { "" => true, s => s.split(',').any(|c| c.trim().eq_ignore_ascii_case("discord")) };
        let url = var("DISCORD_WEBHOOK_URL");
        (on && !url.is_empty() && !url.trim_start().starts_with('$')).then_some(Discord { url })      // "${X}" 그대로 = 설정이 안 채워짐
    }
    pub fn say(&self, user: &str, lv: &str, text: &str) -> Reply {
        let (mark, color, _) = level(lv).unwrap_or(("", 0x95A5A6, false));
        let mut t = redact(&format!("{mark} [{}] {text}", lv.to_uppercase()));
        if t.chars().count() > DESC_MAX { t = t.chars().take(DESC_MAX - 7).collect::<String>() + " …(cut)" }
        let v = json!({"username": user, "embeds": [{"description": t, "color": color}]});
        self.curl(10, &format!("header = \"Content-Type: application/json\"\ndata-raw = {}\n", q(&v.to_string())))
    }
    /// 글(2,000자까지)에 파일 하나를 붙여서.
    pub fn file(&self, user: &str, text: &str, path: &Path) -> Reply {
        let v = json!({"username": user, "content": redact(text)});
        self.curl(30, &format!("form = {}\nform = {}\n", q(&format!("payload_json={};type=application/json", q(&v.to_string()))), q(&format!("file=@{}", q(&path.to_string_lossy())))))
    }
    /// 주소는 자격증명이다 → 인자가 아니라 표준 입력으로(프로세스 목록에 안 보이게), 오류 글에서도 지운다.
    fn curl(&self, secs: u32, rest: &str) -> Reply {
        let run = || {
            let mut c = Command::new("curl").args(["-q", "-sS", "-m", &secs.to_string(), "-A", "generic-client", "-K", "-", "-w", "\n%{http_code} %header{retry-after}"])
                .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
            c.stdin.take().unwrap().write_all(format!("url = {}\n{rest}", q(&self.url)).as_bytes())?;
            c.wait_with_output()
        };
        let o = match run() { Ok(o) => o, Err(e) => return Reply { body: format!("curl: {e}"), ..Default::default() } };
        let out = String::from_utf8_lossy(&o.stdout);
        let (body, tail) = out.rsplit_once('\n').unwrap_or(("", ""));
        let (code, wait) = tail.split_once(' ').unwrap_or(("0", ""));
        let code = if o.status.success() { code.parse().unwrap_or(0) } else { 0 };
        Reply { code, wait: (!wait.is_empty()).then(|| wait.into()), body: redact(&if code == 0 { String::from_utf8_lossy(&o.stderr).trim().replace(&self.url, "<address>") } else { body.into() }) }
    }
}
/// curl 설정 글의 따옴표 묶음(폼 값 안의 따옴표도 같은 규칙이다).
pub(crate) fn q(s: &str) -> String { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")) }

/// 웹훅 주소·봇 토큰을 가린다(그 자체가 자격증명이다).
pub fn redact(s: &str) -> String {
    let (mut out, mut i, mut prev) = (String::new(), 0, ' ');
    while let Some(c) = s[i..].chars().next() {
        let (n, rep) = secret(&s[i..], prev).unwrap_or((c.len_utf8(), &s[i..i + c.len_utf8()]));
        out.push_str(rep);
        prev = s[i..i + n].chars().next_back().unwrap();
        i += n;
    }
    out
}
fn secret(t: &str, prev: char) -> Option<(usize, &'static str)> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let run = |from: usize, ok: &dyn Fn(char) -> bool| t[from..].find(|c| !ok(c)).unwrap_or(t.len() - from);
    if let Some(u) = t.strip_prefix("https://") {
        let n = u.find(|c: char| c.is_whitespace() || "\"')]".contains(c)).unwrap_or(u.len());
        let (host, path) = u[..n].split_once('/')?;
        let on = |h: &str| host == h || host.ends_with(&format!(".{h}"));
        if (on("discord.com") || on("discordapp.com")) && path.starts_with("api/webhooks/") { return Some((8 + n, "…/webhooks/<redacted>")) }
        return (host == "hooks.slack.com").then_some((8 + n, "https://hooks.slack.com/<redacted>"));
    }
    let key = |from: usize| run(from, &|c| word(c) || c == '-');
    let digits = |from: usize| { let d = run(from, &|c| c.is_ascii_digit()); (d > 0 && t[from + d..].starts_with(':')).then_some(d) };
    if t.starts_with("bot") { if let Some(d) = digits(3) { let k = key(4 + d); if k > 0 { return Some((4 + d + k, "bot<redacted>")) } } }
    if word(prev) { return None }
    if let Some(d) = digits(0) { let k = key(d + 1); if d >= 6 && k >= 30 { return Some((d + 1 + k, "<redacted-token>")) } }
    let b = t.as_bytes();
    if t.starts_with("xox") && b.len() > 5 && b[3].is_ascii_lowercase() && b[4] == b'-' && key(5) > 0 { return Some((5 + key(5), "xox?-<redacted>")) }
    (t.starts_with("xapp-") && key(5) > 0).then(|| (5 + key(5), "xapp-<redacted>"))
}

pub fn outbox() -> PathBuf { std::env::var_os("ALERT_OUTBOX_DIR").filter(|d| !d.is_empty()).map_or("data/alert_outbox".into(), PathBuf::from) }
fn letters(dir: &Path) -> Res<Vec<PathBuf>> {
    let mut v = fs::read_dir(dir).and_then(|l| l.map(|e| Ok(e?.path())).collect::<std::io::Result<Vec<_>>>()).map_err(|e| format!("alert box {}: {e}", dir.display()))?;
    v.retain(|p| p.extension().is_some_and(|x| x == "json"));
    v.sort();
    Ok(v)
}

static SEQ: AtomicU32 = AtomicU32::new(0);
/// 알림 하나를 남긴다. 다 쓴 뒤 이름을 바꿔 단다 — 비우는 쪽이 반쯤 쓴 파일을 읽지 않게.
pub fn put(dir: &Path, now: f64, source: &str, lv: &str, text: &str) -> Res<()> {
    let e = |x: std::io::Error| format!("alert box {}: {x}", dir.display());
    fs::create_dir_all(dir).map_err(e)?;
    if letters(dir)?.len() >= MAX { return Err(format!("the alert box is full ({MAX}) — could not leave: {}", redact(text))) }
    let name = dir.join(format!("{:013}_jobs{}_{:06}", (now * 1000.0) as i64, std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let tmp = name.with_extension("tmp");
    fs::write(&tmp, json!({"t": now, "level": lv, "text": text, "source": source}).to_string()).and_then(|_| fs::rename(&tmp, name.with_extension("json"))).map_err(e)
}

#[derive(Default, Debug)]
pub struct Flushed { pub sent: usize, pub left: usize, pub dropped: usize, pub busy: bool }

/// 보관함을 비운다. post = None 이면 보낼 곳이 없다(낡은 것·깨진 것만 치운다).
pub fn flush(dir: &Path, now: f64, post: Option<Post>) -> Res<Flushed> {
    let mut out = Flushed::default();
    if !dir.is_dir() { return Ok(out) }
    let lock = File::options().append(true).create(true).open(dir.join(".lock")).map_err(|e| format!("lock of the alert box: {e}"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(Flushed { busy: true, left: letters(dir)?.len(), ..out }),
        Err(TryLockError::Error(e)) => return Err(format!("lock of the alert box: {e}")),
    }
    let mut fails = 0;
    for p in letters(dir)? {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let raw = match fs::read(&p) { Ok(b) => b, Err(e) => { eprintln!("alert box: could not be read this time ({name}) — again next time: {e}"); continue } };      // a read error is not a broken file
        let v: Value = serde_json::from_slice(&raw).unwrap_or_default();
        let (Some(t), Some((_, _, urgent)), Some(text), true) = (v["t"].as_f64().filter(|t| (0.0..1e11).contains(t)), v["level"].as_str().and_then(level), v["text"].as_str(), v["source"].is_null() || v["source"].is_string()) else {
            eprintln!("an unreadable file of the alert box was put aside ({name}): {}", redact(&String::from_utf8_lossy(&raw).chars().take(200).collect::<String>()));
            fs::rename(&p, p.with_extension("bad")).map_err(|e| format!("{name}: {e}"))?;
            out.dropped += 1;
            continue
        };
        let gone = || match fs::remove_file(&p) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("could not delete {name}: {e}")), _ => Ok(()) };
        if now - t > MAX_AGE_S {
            eprintln!("alert box: dropped an alert that could not be sent for more than 48 hours — {}", redact(text));
            gone()?;
            out.dropped += 1;
            continue
        }
        let Some(post) = post else { break };
        let at = iso_naive(((t + 9.0 * 3600.0) * 1e6) as i64);
        // 데스크·예약 실행기는 모든 알림을 여기로 보낸다 → 바로 나가면 늦은 것이 아니다
        let on_time = now - t < ON_TIME_S && (name.contains("_desk") || name.contains("_jobs"));
        let late = if on_time { String::new() } else { format!("⏪ delivered late (written {} {} KST) ", &at[5..10], &at[11..16]) };
        let (user, lv, text) = (v["source"].as_str().filter(|s| !s.is_empty()).unwrap_or("auto_trader"), v["level"].as_str().unwrap_or(""), late + text);
        let mut r = post(user, lv, &text);
        if let (false, true, Some(s)) = (r.ok(), urgent, r.again()) { std::thread::sleep(Duration::from_secs_f64(s)); r = post(user, lv, &text) }
        if r.ok() {
            gone()?;                     // 못 지우면 여기서 끝낸다 — 계속하면 다음에 모두 두 번 간다
            out.sent += 1;
            fails = 0;
            std::thread::sleep(GAP);
        } else {
            eprintln!("not sent to Discord ({name}): HTTP {} {}", r.code, r.body.chars().take(200).collect::<String>());
            if r.code == 400 { continue }        // 이 글을 거절. 디스코드는 살아 있으니 뒤의 것을 막지 않는다
            fails += 1;
            if on_time || fails >= STOP_AFTER { break }      // 늦음 표시가 없는 알림은 순서가 뜻이다('정상' 뒤에 '멈춤'이 가면 안 된다) → 다음 차례에 이것부터
        }
    }
    out.left = letters(dir)?.len();
    let _ = lock.unlock();      // 같은 프로세스의 다른 실행 흐름이 막 띄운 자식이 손잡이를 잠깐 물고 있어도 풀리게
    Ok(out)
}
