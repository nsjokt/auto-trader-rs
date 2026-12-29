//! 맥 지킴이 — launchd 가 2분마다 한 번 부른다. 컨테이너 안에서는 도커가 죽을 때 같이 죽으므로 맥에서 돈다.
//!   도커(OrbStack)가 멈춤 → `orbctl start`(12번 겪은 조용한 정지: 봇이 39분 멈춰도 알림이 없었다)
//!   헬스체크가 약 20분 unhealthy 인 컨테이너 → 다시 시작
//!   안 도는 컨테이너 · 되풀이해 죽는 컨테이너 · 모자란 디스크 → 알림만(고칠 것이 사람 몫이다)
//! 데스크탑 아래(저장소·원장 백업·.env)는 열지 않는다: launchd 가 띄운 프로그램은 권한 대답을 기다리며 끝없이 매달리고, 앞 실행이 안 끝나면 launchd 는 다음을 띄우지 않아 감시가 통째로 죽는다(12-26). 백업은 예약 실행기와 화면이 본다.
//! `~/.at_orbstack_paused` 가 있으면 손으로 만지는 중이라 아무것도 살리지 않는다.
use crate::{replace, stack, Res};
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

const TICKS: u64 = 10;              // 이만큼 잇따라 unhealthy(깨어 있는 약 20분) — 맥이 깬 직후의 낡은 상태로는 움직이지 않는다
const GAP_S: f64 = 300.0;           // 관측이 이보다 뜸하면(맥이 잠) 잇따른 것이 아니다
const WINDOW_S: f64 = 1800.0;       // 같은 알림의 간격 · 되풀이 정지를 세는 창
const FLAPS: usize = 3;
const GONE: u64 = 3;                // 이만큼 잇따라 안 돌고 있으면(약 6분) 알린다 — 배포로 갈아 끼우는 몇 초와 이어받기 훈련 90초는 지나간다
const DISK_S: f64 = 21_600.0;       // 디스크 알림의 간격
/// 한 번 실행의 끝(초) — 못 살릴 때의 가장 긴 길(물음 10 + 4 + 10, 켜기 60, 기다림 57, 다시 보기 16 = 157초)에 알림 보내기까지 더한 것보다 길게.
pub const LIMIT_S: u64 = 240;

/// dir = 상태·기록 폴더(데스크탑 밖). tell = (수준, 글).
pub struct Dog<'a> { pub docker: String, pub orbctl: String, pub df: String, pub dir: PathBuf, pub pause: PathBuf, pub now: &'a dyn Fn() -> f64, pub sleep: &'a dyn Fn(f64), pub tell: &'a dyn Fn(&str, &str) -> Res<()> }

impl Dog<'_> {
    pub fn log(&self, msg: &str) {
        let at = at_runtime::replay::iso_naive((((self.now)() + 9.0 * 3600.0) * 1e6) as i64);
        let (line, f) = (format!("{} {msg}", &at[..19]), self.dir.join("watchdog.log"));
        println!("{line}");
        if std::fs::metadata(&f).is_ok_and(|m| m.len() > 1_000_000) { if let Err(e) = std::fs::rename(&f, self.dir.join("watchdog.log.1")) { println!("기록을 못 넘김: {e}") } }
        if let Err(e) = std::fs::File::options().append(true).create(true).open(&f).and_then(|mut f| writeln!(f, "{line}")) { println!("기록 {}: {e}", f.display()) }      // 화면 출력은 launchd 가 따로 남긴다
    }
    /// 갔나. 못 간 알림은 기록에 남기고, 부르는 쪽은 '알렸다'고 적지 않는다(다음 실행이 다시 보낸다).
    fn say(&self, level: &str, msg: &str) -> bool {
        self.log(&format!("[{level}] {msg}"));
        (self.tell)(level, msg).map_err(|e| self.log(&format!("알림 못 남김: {e}"))).is_ok()
    }
    /// 도커가 답하나. 멈춘 도커는 답 없이 매달리므로 10초만 기다린다.
    fn up(&self) -> bool { within(Command::new(&self.docker).args(["version", "--format", "{{.Server.Version}}"]), 10).is_ok() }
    /// 켜고, 잠깐 뒤에도 살아 있나까지 본다. `orbctl stop` 은 절대 부르지 않는다: 다시 뜨는 중을 고장으로 보고 멀쩡한 것을 끄는 되풀이가 있었다(07-14).
    fn start(&self) -> &'static str {
        if let Err(e) = within(Command::new(&self.orbctl).arg("start"), 60) { self.log(&e) }
        let until = (self.now)() + 45.0;
        while !self.up() { if (self.now)() > until { return "down" } (self.sleep)(2.0) }
        (self.sleep)(6.0);
        if self.up() { "stable" } else { "unstable" }
    }
    fn revive(&self, st: &mut Value, now: f64) -> i32 {
        self.log("도커 멈춤 확정 — orbctl start");
        let r = self.start();
        let mut l: Vec<f64> = st["restart_history"].as_array().into_iter().flatten().filter_map(Value::as_f64).filter(|t| now - t <= WINDOW_S).collect();
        l.push(now);
        let (key, level, msg) = match r {
            "down" => ("restart_fail", "emergency", "도커(OrbStack)가 멈췄고 `orbctl start` 로 살아나지 않음 — 모의매매 전체 정지. 손으로 `orbctl stop && orbctl start` 뒤 `docker ps`.".to_string()),
            "unstable" => ("restart_unstable", "emergency", "도커(OrbStack)가 떴다가 곧바로 다시 죽음 — 디스크 여유와 이미지 손상을 확인.".into()),
            _ if l.len() >= FLAPS => ("restart_flapping", "emergency", format!("도커(OrbStack)가 30분 동안 {}번 멈춰 다시 켬 — 원인 확인 필요(디스크·잠자기).", l.len())),
            _ => ("restart_ok", "warning", "도커(OrbStack)가 멈춰 있어 다시 켬 — 컨테이너는 스스로 다시 뜬다.".into()),
        };
        st["restart_history"] = json!(l);
        if st["last_key"] != key || !recent(&st["last_alert_ts"], now, WINDOW_S) { if self.say(level, &msg) { st["last_key"] = json!(key); st["last_alert_ts"] = json!(now) } } else { self.log(&msg) }
        (r != "stable") as i32
    }
    fn unhealthy(&self) -> Res<String> { within(Command::new(&self.docker).args(["ps", "--filter", "health=unhealthy", "--format", "{{.Names}}"]), 10) }
    /// 잇따라 unhealthy 인 컨테이너를 다시 시작한다. 헬스체크가 있는 것만(데스크·시세·화면) — 매매는 rustguard 가 이어받고 데스크가 알린다.
    fn sick(&self, st: &mut Value, now: f64) -> Res<()> {
        let s = self.unhealthy()?;
        let fresh = now - st["wedge_ts"].as_f64().unwrap_or(0.0) <= GAP_S;
        let mut next = json!({});
        for n in s.lines().filter(|n| stack::SERVICES.iter().any(|x| stack::container(x) == *n)) {
            let k = if fresh { st["wedge"][n].as_u64().unwrap_or(0) } else { 0 } + 1;
            self.log(&format!("{n} unhealthy {k}/{TICKS}"));
            if k < TICKS { next[n] = json!(k); continue }
            match within(Command::new(&self.docker).args(["restart", n]), 60) { Ok(_) => self.say("warning", &format!("{n} 이 20분 넘게 unhealthy → 다시 시작함.")), Err(e) => self.say("emergency", &format!("{n} 이 20분 넘게 unhealthy 인데 다시 시작하지 못함 — 손으로 확인: {e}")) };
        }
        (st["wedge"], st["wedge_ts"]) = (next, json!(now));
        Ok(())
    }
    /// 안 도는 것과 되풀이해 죽는 것. unhealthy 로는 안 보인다 — 다시 뜰 때마다 헬스 상태가 starting 으로 돌아가고, 멈춘 것에는 상태가 없다.
    fn gone(&self, st: &mut Value, now: f64) -> Res<()> {
        let have = within(Command::new(&self.docker).args(["ps", "-a", "--format", "{{.Names}} {{.State}}"]), 10)?;
        let fresh = now - st["gone_ts"].as_f64().unwrap_or(0.0) <= GAP_S;
        let mut next = json!({});
        for n in stack::SERVICES.map(stack::container) {
            let old = &st["gone"][&n];
            let state = have.lines().find_map(|l| l.split_once(' ').filter(|x| x.0 == n).map(|x| x.1.trim())).unwrap_or("없음");
            let k = if state == "running" { 0 } else if fresh { old["n"].as_u64().unwrap_or(0) + 1 } else { 1 };
            // 도커가 다시 띄운 횟수 — 창이 지났거나 새로 만든 것이면(줄어듦) 거기서부터 다시 센다
            let died = if state == "없음" { 0 } else { let s = within(Command::new(&self.docker).args(["inspect", "-f", "{{.RestartCount}}", &n]), 10)?; s.trim().parse::<u64>().map_err(|_| format!("{n}: 다시 시작 횟수를 못 읽음 {s:?}"))? };
            let (mut from, mut at) = (old["from"].as_u64().unwrap_or(died), old["at"].as_f64().unwrap_or(now));
            if died < from || !(0.0..=WINDOW_S).contains(&(now - at)) { (from, at) = (died, now) }
            let mut told = old["told"].as_f64().filter(|_| recent(&old["told"], now, WINDOW_S));      // 이 창에 이미 알렸다
            if told.is_none() && died - from >= FLAPS as u64 { if self.say("emergency", &format!("{n} 이 30분 안에 {}번 죽고 다시 떴다 — `docker logs {n}` 의 마지막 줄에 까닭이 있다.", died - from)) { (from, at, told) = (died, now, Some(now)) } }
            else if k % (WINDOW_S as u64 / 120) == GONE { self.say("emergency", &format!("{n} 이 {}분 넘게 안 돌고 있다({state}) — 손으로 확인. 일부러 멈췄으면 `touch ~/.at_orbstack_paused`.", (k - 1) * 2)); }
            next[&n] = json!({"n": k, "from": from, "at": at, "told": told});
        }
        (st["gone"], st["gone_ts"]) = (next, json!(now));
        Ok(())
    }
    /// 맥 디스크 — 가득 차면 도커가 멈추고 원장도 못 적는다.
    fn disk(&self, st: &mut Value, now: f64) -> Res<()> {
        let gb = stack::free_gb(&within(Command::new(&self.df).args(["-k", "/"]), 10)?)?;
        if gb < stack::DISK_GB && !recent(&st["disk_ts"], now, DISK_S) && self.say("emergency", &format!("맥 디스크 여유 {gb:.1}GB — {:.0}GB 아래면 도커가 멈출 수 있다. 끝난 작업 폴더의 rust/target 부터 비운다.", stack::DISK_GB)) { st["disk_ts"] = json!(now) }
        Ok(())
    }
    /// 보기만.
    pub fn look(&self) -> String {
        let sick = self.unhealthy().map_or_else(|e| e, |s| if s.trim().is_empty() { "없음".into() } else { s.trim().replace('\n', ", ") });
        format!("도커 {} · 손으로 멈춘 표시 {} · unhealthy {sick}", if self.up() { "정상" } else { "답 없음" }, if self.pause.exists() { "있음" } else { "없음" })
    }
    /// 한 번. 반환 = 종료 코드(1 = 도커를 못 살림).
    pub fn tick(&self) -> i32 {
        if let Err(e) = std::fs::create_dir_all(&self.dir) { println!("{}: {e}", self.dir.display()) }      // 기록을 못 남겨도 도커는 살린다
        let (file, now) = (self.dir.join("state.json"), (self.now)());
        let mut st = match std::fs::read_to_string(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
            r => r.map_err(|e| e.to_string()).and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string())).and_then(|v: Value| if v.is_object() { Ok(v) } else { Err("모양이 다름".into()) })
                .unwrap_or_else(|e| { self.log(&format!("앞 상태를 못 읽어 처음부터 센다: {e}")); json!({}) }),
        };
        let paused = self.pause.exists();
        let mut rc = 0;
        if self.up() {
            if st["down"] == true { self.log("도커 정상"); st["down"] = json!(false) }
            if !paused { for r in [self.sick(&mut st, now), self.gone(&mut st, now)] { if let Err(e) = r { self.log(&e) } } }
        } else if paused {
            self.log("도커 멈춤 — 손으로 멈춘 표시(~/.at_orbstack_paused)가 있어 두고 본다");
            st["down"] = json!(true);
        } else {
            (self.sleep)(4.0);      // 맥이 막 깼거나 디스크가 바쁜 한순간일 수 있다
            if self.up() { self.log("도커가 한순간 답이 없었음 — 그대로 둔다") } else { st["down"] = json!(true); rc = self.revive(&mut st, now) }
        }
        if let Err(e) = self.disk(&mut st, now) { self.log(&format!("디스크를 못 잼: {e}")) }
        if let Err(e) = replace(&file, &st.to_string()) { self.log(&format!("상태를 못 적음: {e}")) }
        rc
    }
}

/// 적어 둔 시각에서 아직 span 초가 안 지났나. 앞날의 시각(시계를 뒤로 돌림)은 없는 것으로 본다 — 그동안 알림이 막히지 않게.
fn recent(at: &Value, now: f64, span: f64) -> bool { at.as_f64().is_some_and(|t| (0.0..span).contains(&(now - t))) }

/// 시간 안에 안 끝나면 죽인다 — 멈춘 도커에 물은 프로그램은 스스로 끝나지 않는다. 출력은 파이프 하나(64KB)를 넘지 않는 것만.
fn within(c: &mut Command, secs: u64) -> Res<String> {
    use std::process::Stdio;
    let what = c.get_program().to_string_lossy().into_owned();
    let e = |x: std::io::Error| format!("{what}: {x}");
    let mut p = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(e)?;
    let t = Instant::now();
    while p.try_wait().map_err(e)?.is_none() {
        if t.elapsed() >= Duration::from_secs(secs) {
            p.kill().map_err(e)?;
            p.wait().map_err(e)?;
            return Err(format!("{what}: {secs}초 안에 답이 없음"));
        }
        std::thread::sleep(Duration::from_millis(10));      // 한 번에 물을 것이 여럿이라 이 간격이 그대로 쌓인다
    }
    let o = p.wait_with_output().map_err(e)?;
    if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).into_owned()) } else { Err(format!("{what} 실패({}): {}", o.status, String::from_utf8_lossy(&o.stderr).trim())) }
}
/// 이 프로그램의 끝을 정해 둔다: 무엇이 매달리든 limit 뒤에는 on_time_out 을 불러 보고 종료 코드 1 로 끝난다 — 그래야 launchd 가 다음 번을 띄운다.
pub fn end_by(limit: Duration, on_time_out: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        std::thread::spawn(on_time_out);      // 기록도 같은 까닭으로 매달릴 수 있다 → 따로 두고 잠깐만 기다린다
        std::thread::sleep(Duration::from_secs(3));
        std::process::exit(1)
    });
}
