//! Sends alerts — from the outbox (data/alert_outbox, one alert = one file) to the Discord webhook in the order they were left. Rules and file format are those of the old Python outbox.
//! Deleted after sending: a death in between or a missing answer sends it once more (better than losing it). Only whoever holds the folder's `.lock` (flock) sends.
//! shortcut: Discord only (there are no keys for Telegram or Slack), add another messenger when one is switched on.
use at_runtime::replay::iso_naive;
use serde_json::{json, Value};
use std::fs::{self, File, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

pub type Res<T> = Result<T, String>;
const MAX: usize = 200;                             // The most it keeps — beyond that new ones are refused (the first signals of a failure are the ones to protect)
const MAX_AGE_S: f64 = 48.0 * 3600.0;               // an alert older than this is of no use even if sent late
const GAP: Duration = Duration::from_millis(500);   // webhook limit (5 per 2 s)
const STOP_AFTER: usize = 2;                        // this many failures in a row = the service is down, stop
const ON_TIME_S: f64 = 600.0;
const DESC_MAX: usize = 3900;                       // the embed body is limited to 4,096 characters — beyond it the whole request is refused

/// Level → (heading, colour, urgent enough to send again at once after a failure?)
fn level(s: &str) -> Option<(&'static str, u32, bool)> {
    Some(match s { "info" => ("ℹ️", 0x3498DB, false), "warning" => ("⚠️", 0xF1C40F, false), "error" => ("❌", 0xE74C3C, true), "emergency" => ("🚨🚨", 0x992D22, true), _ => return None })
}

/// Discord's answer. code 0 = no answer received (broken off or timed out — it may have arrived).
#[derive(Clone, Default, Debug)]
pub struct Reply { pub code: u16, pub wait: Option<String>, pub body: String }
impl Reply {
    pub fn ok(&self) -> bool { matches!(self.code, 200 | 204) }
    /// If an immediate second try is worth it, the seconds to wait before it.
    fn again(&self) -> Option<f64> {
        match self.code { 500.. => Some(0.5), 429 => Some(self.wait.as_ref().and_then(|w| w.parse().ok()).unwrap_or(1.0)).filter(|s| (0.0..=5.0).contains(s)), _ => None }
    }
}
pub type Post<'a> = &'a dyn Fn(&str, &str, &str) -> Reply;      // (sender's name, level, text)

pub struct Discord { pub url: String }
/// Discord refuses a sender whose name contains its own (HTTP 400): the alert that its commands cannot be read would never arrive.
fn name(user: &str) -> String { user.to_lowercase().contains("discord").then(|| "auto_trader".into()).unwrap_or_else(|| user.into()) }
impl Discord {
    pub fn from_env() -> Option<Discord> {
        let var = |k| std::env::var(k).unwrap_or_default();
        let on = match var("NOTIFY_CHANNELS").as_str() { "" => true, s => s.split(',').any(|c| c.trim().eq_ignore_ascii_case("discord")) };
        let url = var("DISCORD_WEBHOOK_URL");
        (on && !url.is_empty() && !url.trim_start().starts_with('$')).then_some(Discord { url })      // a literal "${X}" = the setting was never filled in
    }
    pub fn say(&self, user: &str, lv: &str, text: &str) -> Reply {
        let (mark, color, _) = level(lv).unwrap_or(("", 0x95A5A6, false));
        let mut t = redact(&format!("{mark} [{}] {text}", lv.to_uppercase()));
        if t.chars().count() > DESC_MAX { t = t.chars().take(DESC_MAX - 7).collect::<String>() + " …(cut)" }
        let v = json!({"username": name(user), "embeds": [{"description": t, "color": color}]});
        self.curl(10, &format!("header = \"Content-Type: application/json\"\ndata-raw = {}\n", q(&v.to_string())))
    }
    /// A text (up to 2,000 characters) with one file attached.
    pub fn file(&self, user: &str, text: &str, path: &Path) -> Reply {
        let v = json!({"username": name(user), "content": redact(text)});
        self.curl(30, &format!("form = {}\nform = {}\n", q(&format!("payload_json={};type=application/json", q(&v.to_string()))), q(&format!("file=@{}", q(&path.to_string_lossy())))))
    }
    /// The address is a credential → it goes in on stdin, not as an argument (so the process list does not show it), and is erased from error texts too.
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
/// A quoted value of a curl config text (quotes inside form values follow the same rule).
pub(crate) fn q(s: &str) -> String { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")) }

/// Hides webhook addresses and bot tokens (they are credentials by themselves).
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
/// Leaves one alert. Written whole, then renamed — so that the sending side never reads a half-written file.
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

/// Empties the outbox. post = None means there is nowhere to send (only stale and broken ones are cleared).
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
        // The desk and the job runner send every alert this way → when it goes out right away it is not late
        let on_time = now - t < ON_TIME_S && (name.contains("_desk") || name.contains("_jobs"));
        let late = if on_time { String::new() } else { format!("⏪ delivered late (written {} {} KST) ", &at[5..10], &at[11..16]) };
        let (user, lv, text) = (v["source"].as_str().filter(|s| !s.is_empty()).unwrap_or("auto_trader"), v["level"].as_str().unwrap_or(""), late + text);
        let mut r = post(user, lv, &text);
        if let (false, true, Some(s)) = (r.ok(), urgent, r.again()) { std::thread::sleep(Duration::from_secs_f64(s)); r = post(user, lv, &text) }
        if r.ok() {
            gone()?;                     // cannot delete = stop here — going on would send everything twice next time
            out.sent += 1;
            fails = 0;
            std::thread::sleep(GAP);
        } else {
            eprintln!("not sent to Discord ({name}): HTTP {} {}", r.code, r.body.chars().take(200).collect::<String>());
            if r.code == 400 { continue }        // this text was refused. Discord is alive, so do not hold up the ones behind it
            fails += 1;
            if on_time || fails >= STOP_AFTER { break }      // for alerts without a "late" mark the order carries the meaning ('stopped' must not follow 'ok') → start with this one next time
        }
    }
    out.left = letters(dir)?.len();
    let _ = lock.unlock();      // so it is released even if a child just started by another thread of this process holds the handle for a moment
    Ok(out)
}
