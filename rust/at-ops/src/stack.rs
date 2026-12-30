//! 배포와 운영 점검 — 맥에서 docker·curl·git 프로그램을 부른다. 상태는 컨테이너 안의 상태 파일과 화면 주소로 읽는다(이미지에 python·sqlite3 가 없다).
use crate::{run, Res};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// 운영 서비스 = docker-compose.yml 의 목록(시험이 대조). 순서 = 올리는 순서: 데스크가 엔진 명세를 새로 쓴 뒤에 매매가 뜬다.
pub const SERVICES: [&str; 9] = ["rustdesk", "marketdata", "rustbot", "rustguard", "dashboard", "scheduler", "messenger", "liqcollector", "obcollector"];
/// 한 프로그램(at-bot)이 나눠 맡은 셋 — 하나만 새 코드면 명세와 엔진이 어긋난다.
const TRADE: [&str; 3] = ["rustdesk", "rustbot", "rustguard"];
const PROJECT: &str = "autotrader-prod";
/// 코드가 아닌 것 — 커밋 안 됐어도 배포를 막지 않는다.
const NOT_CODE: [&str; 5] = ["docs/", ".claude/", "ROADMAP", "RESTART_", "HISTORY"];
/// Error lines of a log. Our programs write no level.
const ERR: [&str; 25] = ["오류", "panicked", "실패", "불일치", "못 받음", "잃음", "안 옴", "안 됨", "데이터 공백", "가격 없음", "한 다리만", "상태 파일:", "refused", "failed", "timed out", "does not match",
    "error", "not received", "lost", "did not arrive", "did not work", "data gap", "no price", "one leg only", "state file:"];      // M106: English words one for one with the Korean ones above (both stay while logs of the last day are still Korean). Not "mismatch": marketdata prints `스냅샷 Copied { … mismatch: [] }` every day — 불일치 needs another English word
/// 알려진 무해한 줄: 바이낸스 권한 응답 · 기동 직후 이름 풀이(스스로 다시 시도).
const BENIGN: [&str; 2] = ["-2015", "Temporary failure in name resolution"];

/// 끝까지 못 간 배포가 올린 이미지의 이름표.
fn failed(s: &str) -> String { format!("{PROJECT}-{s}:failed") }
pub fn container(svc: &str) -> String { format!("{PROJECT}-{svc}-1") }
pub fn errors(log: &str) -> Vec<&str> { log.lines().filter(|l| ERR.iter().any(|w| l.contains(w)) && !BENIGN.iter().any(|w| l.contains(w))).collect() }

/// 2시간봉 마감과 그 뒤 1분을 피하려면 몇 초 기다리나 — minutes = 하려는 일이 걸리는 시간.
pub fn wait_s(now: f64, minutes: f64) -> f64 {
    let past = now.rem_euclid(7200.0);
    if past < 60.0 { 60.0 - past } else if 7200.0 - past < minutes * 60.0 { 7260.0 - past } else { 0.0 }
}

/// now·sleep = 시험이 가짜 시계를 넣는다.
pub struct Ops<'a> { pub root: PathBuf, pub docker: String, pub curl: String, pub web: String, pub now: &'a dyn Fn() -> f64, pub sleep: &'a dyn Fn(f64) }

struct State { up: bool, health: String, restarts: i64, started: String }
/// 엔진 자리 하나: 명세가 Rust 로 돌라는 것만. 상태 파일이 없으면 Null.
pub struct Seat { pub name: String, pub v: Value }
impl Seat {
    /// 이 프로그램이 이 상태로 1분 안에 적었나.
    fn at(&self, owner: &str, state: &str, now: f64) -> bool { self.v["owner"] == owner && self.v["state"] == state && self.age(now).is_some_and(|a| a < 60.0) }
    fn age(&self, now: f64) -> Option<f64> { Some(now - self.v["now"].as_f64()?) }
    fn trouble(&self, now: f64) -> Option<String> {
        let state = self.v["state"].as_str().unwrap_or("no status file");
        if let Some(f) = self.v["fault"].as_str() { return Some(format!("{}: {f}", self.name)) }
        if state != "running" { return Some(format!("{}: {state}", self.name)) }
        (!self.at("rust", "running", now)).then(|| format!("{}: {} · {:.0} s ago", self.name, self.v["owner"], self.age(now).unwrap_or(f64::NAN)))
    }
}
pub struct Seats { pub all: Vec<Seat>, pub desk: Value, specs: BTreeMap<String, Value> }
impl Seats {
    pub fn trouble(&self, now: f64) -> Vec<String> {
        let mut l: Vec<String> = self.all.iter().filter_map(|s| s.trouble(now)).collect();
        if self.all.is_empty() { l.push("not one engine spec".into()) }
        let (d, held) = (&self.desk, |k: &str| self.desk["held"].as_array().is_some_and(|h| h.iter().any(|x| x == k)));
        if d["now"].as_f64().is_none_or(|t| now - t >= 60.0) { l.push("desk: the state has not changed for more than a minute".into()) }
        l.extend(["tell", "account", "alive"].iter().filter(|k| !held(k)).map(|k| format!("desk: does not hold {k}")));
        l.extend(d["errors"].as_object().into_iter().flatten().map(|(k, e)| format!("desk {k}: {}", e.as_str().unwrap_or("?"))));
        l
    }
}

impl Ops<'_> {
    pub fn new(root: PathBuf) -> Ops<'static> {
        Ops { root, docker: "docker".into(), curl: "curl".into(), web: "http://127.0.0.1:8000".into(), now: &crate::now_s, sleep: &crate::nap }
    }
    pub fn dk(&self, a: &[&str]) -> Res<String> { run(Command::new(&self.docker).args(a).current_dir(&self.root)) }
    fn inside(&self, svc: &str, cmd: &str) -> Res<String> { self.dk(&["exec", &container(svc), "sh", "-c", cmd]) }
    /// (HTTP 코드, 본문)
    fn http(&self, method: &str, path: &str) -> Res<(u16, String)> {
        let s = run(Command::new(&self.curl).args(["-q", "-sS", "-m", "30", "-X", method, "-w", "\n%{http_code}", &format!("{}{path}", self.web)]))?;
        let (body, code) = s.rsplit_once('\n').ok_or("screen: odd answer")?;
        Ok((code.trim().parse().map_err(|_| "screen: odd answer")?, body.into()))
    }
    fn json(&self, path: &str) -> Res<Value> {
        let (code, body) = self.http("GET", path)?;
        if code != 200 { return Err(format!("{path}: HTTP {code}")) }
        serde_json::from_str(&body).map_err(|e| format!("{path}: {e}"))
    }

    // ── 읽기 ──
    fn state(&self, svc: &str) -> Res<State> {
        let s = self.dk(&["inspect", "-f", "{{.State.Status}} {{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}} {{.RestartCount}} {{.State.StartedAt}}", &container(svc)])?;
        let [st, h, n, at] = s.split_whitespace().collect::<Vec<_>>()[..] else { return Err(format!("{svc}: odd answer of docker inspect: {s}")) };
        Ok(State { up: st == "running", health: h.into(), restarts: n.parse().map_err(|_| format!("{svc}: restart count {n}"))?, started: at.into() })
    }
    /// 표준 출력과 오류 출력을 함께.
    fn log(&self, name: &str, since: &str) -> Res<String> {
        let o = Command::new(&self.docker).args(["logs", name, "--since", since]).stdin(Stdio::null()).output().map_err(|e| format!("docker: {e}"))?;
        let s = String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned();
        if o.status.success() { Ok(s) } else { Err(format!("could not read the log of {name}: {}", s.trim())) }
    }
    pub fn seats(&self) -> Res<Seats> {
        let (mut specs, mut st, mut desk) = (BTreeMap::new(), BTreeMap::new(), Value::Null);
        // 명세는 꼭 있어야 하고, 아직 없는 상태 파일은 '상태 파일 없음' 으로 나온다. 있는데 못 읽으면 오류
        for v in stream(&self.inside("rustdesk", "cd /app/data && cat rust/*.spec.json && for f in manual/manual.spec.json rust/*.status.json manual/manual.status.json desk.status.json; do [ ! -e $f ] || cat $f || exit 1; done")?)? {
            if v.get("held").is_some() { desk = v }
            else if let Some(e) = v["engine"].as_str() { st.insert(e.to_string(), v); }
            else if let Some(n) = v["name"].as_str() { specs.insert(n.to_string(), v); }
            else { return Err(format!("state or spec files of an unknown owner: {}", v.to_string().chars().take(120).collect::<String>())) }
        }
        let all = specs.iter().filter(|(_, s)| s["runtime"].as_str().is_none_or(|r| r == "rust")).map(|(n, _)| Seat { name: n.clone(), v: st.remove(n).unwrap_or(Value::Null) }).collect();
        Ok(Seats { all, desk, specs })
    }
    /// 배포 앞뒤에 같아야 하는 것: 자본 · 보유(주식까지). 화면 서버가 원장에서 읽어 준다.
    fn book(&self) -> Res<(f64, Vec<String>)> {
        let (r, h) = (self.json("/api/reconciliation")?, self.json("/api/health/full")?);
        if let Some(e) = r["trades_error"].as_str().or(h["positions_error"].as_str()) { return Err(e.into()) }
        let mut l: Vec<String> = r["active_positions_db"].as_array().ok_or("could not read the ledger's holdings")?.iter().map(|p| Some(format!("{} {} ${:.2}", p["engine"].as_str()?, p["symbol"].as_str()?, p["size_usd"].as_f64()?))).collect::<Option<_>>().ok_or("a holding of the ledger has an empty field")?;
        l.extend(h["positions"].as_array().ok_or("could not read the holdings")?.iter().map(|p| p["symbol"].as_str().map(String::from).ok_or("a holding has no symbol")).collect::<Result<Vec<_>, _>>()?);
        l.sort();
        Ok((r["risk_capital"].as_f64().ok_or("could not read the capital")?, l))
    }

    // ── 배포 ──
    pub fn wait(&self, minutes: f64) {
        loop {
            let s = wait_s((self.now)(), minutes);
            if s <= 0.0 || crate::stopped() { return }
            println!("waiting {s:.0} s to keep clear of the 2-hour bar close");
            (self.sleep)(s);
        }
    }
    fn git(&self, a: &[&str]) -> Res<String> { run(Command::new("git").args(a).current_dir(&self.root)) }
    /// 빌드 → 봉 마감 피하기 → 원장 백업 → 데스크(명세) → 나머지 → 확인. 반환 = 문제 목록(빈 것 = 통과).
    pub fn release(&self, names: &[String]) -> Res<Vec<String>> {
        let svcs = plan(names)?;
        let dirty: Vec<String> = self.git(&["status", "--porcelain"])?.lines().filter(|l| !l.get(3..).is_some_and(|p| NOT_CODE.iter().any(|n| p.starts_with(n)))).take(10).map(String::from).collect();
        if !dirty.is_empty() { return Err(format!("there is code that is not committed — only committed code is released:\n{}", dirty.join("\n"))) }
        let sha = self.git(&["rev-parse", "HEAD"])?.trim().to_string();
        println!("release {}: {}", &sha[..8], svcs.join(" → "));
        let built = format!("{}Z", &at_runtime::replay::iso_naive(((self.now)() * 1e6) as i64)[..19]);
        let dc = |a: &[&str]| -> Res<String> {
            run(Command::new(&self.docker).args(["compose", "-p", PROJECT, "--env-file", ".env.prod"]).args(a).current_dir(&self.root).env("GIT_SHA", &sha).env("BUILD_TIME", &built))
        };
        // 되돌릴 이름: 지금 도는 이미지에 :prev 를 붙인다. 빌드 앞이어야 한다 — 새 빌드가 :latest 를 가져가면 이름 잃은 옛 이미지는 그 자리에서 지워진다(containerd 저장소)
        for s in &svcs {
            match self.dk(&["inspect", "-f", "{{.Image}} {{range .Config.Env}}{{.}} {{end}}", &container(s)]) {
                Ok(x) if x.contains(&format!(" GIT_SHA={sha} ")) => println!("{s}: this code runs already — the tag of the previous image stays where it is"),      // moving it would lose the previous code to go back to
                Ok(x) if self.dk(&["image", "inspect", "-f", "{{.Id}}", &failed(s)]).is_ok_and(|id| x.split_whitespace().next() == Some(id.trim())) => println!("{s}: the running image is of a release that did not finish — :prev stays on the one before"),      // without the tag docker answers with an error = not a failed release
                Ok(x) if x.starts_with("sha256:") => match self.dk(&["tag", x.split_whitespace().next().unwrap_or_default(), &format!("{PROJECT}-{s}:prev")]) {
                    Err(e) if e.contains("No such image") => println!("{s}: the running image is not in the store, :prev stays on an older one — to go back, build that commit again"),      // the last release stopped after the build. Refusing here would leave no way to release
                    r => { r.map_err(|e| format!("{s} tag on the previous image — {e}"))?; }
                },
                Ok(_) => return Err(format!("{s}: could not read the present image")),      // the answer holds environment variables, so it is not written out
                Err(e) if ["no such object", "no such container"].iter().any(|n| e.to_lowercase().contains(n)) => println!("{s}: nothing is running, so the previous image could not be tagged ({e})"),
                Err(e) => return Err(format!("{s}: could not read the present image — {e}")),
            }
        }
        let mut a = vec!["build"];
        a.extend(&svcs);
        dc(&a).map_err(|e| format!("build — {e}"))?;      // all are built first, to keep the time down short
        self.wait(8.0);
        let before = self.book();
        // the backup is made with the new image — the running container may still have the old wiring
        println!("{}", dc(&["run", "--rm", "--no-deps", "-T", "scheduler", "at-jobs", "backup"]).map_err(|e| format!("ledger backup — {e}"))?.trim());
        for (i, s) in svcs.iter().enumerate() {
            let r = dc(&["up", "-d", "--no-deps", s]).map_err(|e| format!("starting {s} — {e}")).and_then(|_| if *s == "rustdesk" { self.specs_written().map_err(|e| format!("engine specs — {e} (the rest is not started)")) } else { Ok(()) });
            let Err(e) = r else { continue };
            // 여기까지 갈린 것은 되돌릴 판이 아니다 → 표를 달아 다음 배포가 :prev 를 그리로 옮기지 않게
            let lost: Vec<String> = svcs[..=i].iter().filter_map(|s| self.dk(&["inspect", "-f", "{{.Image}}", &container(s)]).and_then(|x| self.dk(&["tag", x.trim(), &failed(s)])).err().map(|e| format!("{s}: {e}"))).collect();
            return Err(if lost.is_empty() { e } else { format!("{e} · could not tag the failed image ({}) — check :prev before the next release", lost.join(" · ")) })
        }
        for s in &svcs { if let Err(e) = self.dk(&["rmi", &failed(s)]) { if !e.to_lowercase().contains("no such image") { println!("{s}: could not take the tag of the failed release off — {e}") } } }
        if svcs.len() == SERVICES.len() { self.retire()? }      // 배선에서 빠진 옛 서비스는 새것이 다 뜬 뒤에 멈춘다
        let up = (self.now)();
        let mut bad = self.settle_down(180.0);
        (self.sleep)((up + 60.0 - (self.now)()).max(0.0));      // 뜨자마자 죽는 것까지 보고 센다
        for s in &svcs { bad.extend(self.check(s, &sha).unwrap_or_else(|e| vec![e])) }
        bad.extend(self.config_gap());
        bad.extend(self.web_ok());
        match (before, self.book()) {
            (Ok(a), Ok(b)) if a.1 == b.1 && (a.0 - b.0).abs() < 0.01 => println!("capital ${:.2} · holdings {} — the same before and after", b.0, b.1.len()),
            (Ok(a), Ok(b)) => bad.push(format!("capital or holdings differ before and after (check whether a trade closed or opened in between): ${:.2} {:?} → ${:.2} {:?}", a.0, a.1, b.0, b.1)),
            (a, b) => bad.push(format!("could not compare capital and holdings before and after: {}", a.err().or(b.err()).unwrap_or_default())),
        }
        Ok(bad)
    }
    /// 새 데스크가 명세를 다 썼나: 같은 프로그램으로 따로 만든 것과 값이 같아질 때까지. 못 만드는 엔진이 있으면 오류.
    fn specs_written(&self) -> Res<()> {
        let until = (self.now)() + 180.0;
        let want = loop {
            match self.inside("rustdesk", "rm -rf /tmp/specs && at-bot spec --config /app/config.yaml --data /app/data --out /tmp/specs --specs-only true >&2 && cat /tmp/specs/*.spec.json") {
                Ok(s) => break stream(&s)?,
                Err(e) if (self.now)() > until => return Err(e),
                Err(_) => (self.sleep)(10.0),      // 막 뜬 컨테이너 — 시간이 다 되면 위에서 그 까닭을 돌려준다
            }
        };
        loop {
            let have = match self.seats() { Ok(s) => s.specs, Err(e) if (self.now)() > until => return Err(e), Err(_) => { (self.sleep)(5.0); continue } };      // 막 뜬 데스크 — 시간 안에서 다시 본다
            let left: Vec<&str> = want.iter().filter_map(|w| { let n = w["name"].as_str().unwrap_or("a spec without a name"); (have.get(n) != Some(w)).then_some(n) }).collect();
            if left.is_empty() { break }
            if (self.now)() > until { return Err(format!("could not be written: {}", left.join(", "))) }
            (self.sleep)(5.0);
        }
        let log = self.log(&container("rustdesk"), &self.state("rustdesk")?.started)?;
        log.lines().find(|l| l.contains("오류") || l.contains("error")).map_or(Ok(()), |l| Err(l.into()))
    }
    /// 배선에 없는 이 프로젝트의 컨테이너(한 번 쓰고 버리는 것은 뺀다).
    fn strangers(&self) -> Res<Vec<String>> {
        let s = self.dk(&["ps", "-a", "--filter", &format!("label=com.docker.compose.project={PROJECT}"), "--filter", "label=com.docker.compose.oneoff=False", "--format", "{{.Names}}"])?;
        Ok(s.lines().filter(|n| !SERVICES.iter().any(|x| container(x) == *n)).map(String::from).collect())
    }
    fn retire(&self) -> Res<()> {
        for n in self.strangers()? {
            println!("stopping and removing {n}, which is no longer in the wiring (images and volumes stay)");
            self.dk(&["stop", &n])?;
            self.dk(&["rm", &n])?;
        }
        Ok(())
    }
    /// 모든 엔진이 운영이고 데스크가 제 일을 다 쥘 때까지. 반환 = 끝내 남은 문제.
    fn settle_down(&self, secs: f64) -> Vec<String> {
        let until = (self.now)() + secs;
        loop {
            let bad = match self.seats() { Ok(s) => { let b = s.trouble((self.now)()); if b.is_empty() { println!("all {} engines running", s.all.len()) } b } Err(e) => vec![e] };
            if bad.is_empty() || (self.now)() > until || crate::stopped() { return bad }
            (self.sleep)(10.0);
        }
    }
    fn check(&self, svc: &str, sha: &str) -> Res<Vec<String>> {
        let until = (self.now)() + 300.0;
        let s = loop {
            let s = self.state(svc)?;
            if (s.up && ["healthy", "none"].contains(&s.health.as_str())) || (self.now)() > until { break s }
            (self.sleep)(10.0);
        };
        let mut bad = vec![];
        if !s.up || !["healthy", "none"].contains(&s.health.as_str()) { bad.push(format!("{svc}: {}", if s.up { &s.health } else { "stopped" })) }
        if s.restarts > 0 { bad.push(format!("{svc}: restarted {} times", s.restarts)) }
        let have = self.inside(svc, "echo $GIT_SHA")?;
        if have.trim() != sha { bad.push(format!("{svc}: old code {}", have.trim())) }
        let log = self.log(&container(svc), &s.started)?;
        let e: Vec<&str> = errors(&log).into_iter().filter(|l| !l.contains("marketdata:8090")).collect();      // 같이 올린 시세 서비스가 뜨는 몇 초. 오래가면 엔진 상태로 남는다
        println!("{svc}: {} · started {} · error lines {}", s.health, s.started.get(..19).unwrap_or("?"), e.len());
        for l in e.iter().take(5) { println!("    {}", l.chars().take(200).collect::<String>()) }
        if !e.is_empty() { bad.push(format!("{svc}: error lines {}", e.len())) }
        Ok(bad)
    }
    /// 화면이 뜨고, 토큰 없는 제어는 막히나(200 = 누구나 누른다 · 503 = 서버에 토큰이 없어 정지도 안 듣는다).
    fn web_ok(&self) -> Vec<String> {
        [("GET", "/app/", 200), ("POST", "/api/risk/state?state=x", 401)].iter().filter_map(|(m, p, want)| match self.http(m, p) {
            Ok((c, _)) if c == *want => { println!("{m} {p} = {c}"); None }
            Ok((c, _)) => Some(format!("{m} {p} = {c} (must be {want})")),
            Err(e) => Some(format!("{m} {p}: {e}")),
        }).collect()
    }

    // ── 이어받기 훈련 ──
    /// rustbot 을 90초 멈춰 rustguard 가 손절·청산을 이어받고 돌려주는지. 신호가 와도 rustbot 은 다시 켠다.
    pub fn drill(&self) -> Res<Vec<String>> {
        self.wait(8.0);
        if crate::stopped() { return Err("stop signal — nothing is done".into()) }
        let coin = |s: &Seats, who: &str, st: &str| -> BTreeSet<String> { s.all.iter().filter(|e| e.v["equity"] != true && e.at(who, st, (self.now)())).map(|e| e.name.clone()).collect() };      // 주식은 하루 한 번 판단이라 이어받을 것이 없다
        let mine = coin(&self.seats()?, "rust", "running");
        if mine.is_empty() { return Err("there is no engine that rustbot is running".into()) }
        let bot = container("rustbot");
        let during = self.dk(&["stop", &bot]).and_then(|_| { (self.sleep)(90.0); self.seats() });
        self.dk(&["start", &bot]).map_err(|e| format!("could not start rustbot again — by hand `docker start {bot}`: {e}"))?;
        let took = coin(&during?, "rustguard", "covering");
        println!("taken over while it was stopped {}/{}", took.len(), mine.len());
        let mut bad: Vec<String> = mine.difference(&took).map(|e| format!("not taken over {e}")).collect();
        bad.extend(self.settle_down(180.0));      // 돌아오지 않은 자리는 주인이 rust 가 아니라 여기서 걸린다
        Ok(bad)
    }

    // ── 보기 ──
    pub fn logs(&self, since: &str) -> Res<Vec<String>> {
        let ps = self.dk(&["ps", "--filter", &format!("name={PROJECT}-"), "--format", "{{.Names}}"])?;
        let mut bad: Vec<String> = SERVICES.iter().filter(|s| !ps.lines().any(|n| n == container(s))).map(|s| format!("{s}: no running container, so no log to look at")).collect();
        for n in ps.lines() {
            let log = self.log(n, since)?;
            let mut l: BTreeMap<String, usize> = BTreeMap::new();
            for e in errors(&log) { *l.entry(mask(e)).or_default() += 1 }
            let (sum, svc) = (l.values().sum::<usize>(), n.trim_start_matches(PROJECT).trim_start_matches('-').trim_end_matches("-1"));
            println!("{svc}: errors {sum} · restarts {}", self.dk(&["inspect", "-f", "{{.RestartCount}}", n])?.trim());
            let mut l: Vec<_> = l.into_iter().collect();
            l.sort_by_key(|x| std::cmp::Reverse(x.1));
            for (t, k) in l.iter().take(5) { println!("    {k}× {t}") }
            if sum > 0 { bad.push(format!("{svc} errors {sum}")) }
        }
        Ok(bad)
    }
    /// 설정은 이미지마다 구워진다 → 매매만 올리면 예약 작업(대조 감시)과 화면은 옛 설정으로 돈다. 반환 = 데스크와 설정이 다른 서비스.
    fn config_gap(&self) -> Vec<String> {
        // config/private.yaml (M107.2) is hashed too when the image has it — `ls` prints nothing in the public shape
        let sum = |s: &str| self.inside(s, "sha256sum /app/config.yaml $(ls /app/config/private.yaml 2>/dev/null)").and_then(|t| { let h: Vec<&str> = t.lines().filter_map(|l| l.split_whitespace().next()).collect(); if !h.is_empty() && h.iter().all(|h| h.len() == 64) { Ok(h.join(" ")) } else { Err(format!("odd config hash: {t:?}")) } });
        let desk = match sum("rustdesk") { Ok(h) => h, Err(e) => return vec![format!("rustdesk: could not look at the config — {e}")] };
        ["rustbot", "rustguard", "scheduler", "dashboard"].iter().filter_map(|s| match sum(s) { Ok(h) if h == desk => None, Ok(_) => Some(format!("{s}: its config.yaml differs from the desk's — released with it")), Err(e) => Some(format!("{s}: could not look at the config — {e}")) }).collect()
    }
    /// 컨테이너 → 엔진 → 화면의 점검 항목(빨강·노랑). 화면이 죽어도 앞의 둘은 나온다.
    pub fn status(&self) -> Res<Vec<String>> {
        let (mut bad, now) = (vec![], (self.now)());
        for s in SERVICES {
            match self.state(s) {
                Ok(x) if x.up && x.health != "unhealthy" => {
                    println!("{s:<13} {} · started {} · restarts {}", if x.health == "none" { "up" } else { &x.health }, x.started.get(..16).unwrap_or("?"), x.restarts);
                    // the count stays until it is made anew → a problem only when it died within the last day
                    let age = x.started.get(..19).ok_or_else(|| "odd shape".to_string()).and_then(at_runtime::replay::parse_iso).map(|t| now - t as f64 / 1e6);
                    match age { Err(e) => bad.push(format!("{s}: could not read when it started {} — {e}", x.started)), Ok(a) if x.restarts > 0 && a < 86400.0 => bad.push(format!("{s}: restarted {} times, the last {:.1} hours ago", x.restarts, a / 3600.0)), _ => {} }
                }
                Ok(x) => bad.push(format!("{s}: {}", if x.up { "unhealthy" } else { "stopped" })),
                Err(e) => bad.push(format!("{s}: could not look at the container — {e}")),
            }
        }
        bad.extend(self.config_gap());
        bad.extend(self.strangers()?.into_iter().map(|n| format!("a container that is not in the wiring {n}")));
        match self.seats() {
            Ok(s) => {
                for e in &s.all {
                    let v = &e.v;
                    let held: Vec<&str> = v["open"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    println!("{:<36} {} {:.0} s ago · ${:.2} · holdings {}{}", e.name, v["state"].as_str().unwrap_or("?"), e.age(now).unwrap_or(f64::NAN), v["engine_capital"].as_f64().unwrap_or(f64::NAN), if held.is_empty() { "none".into() } else { held.join(",") }, v["entry_block"].as_str().map_or(String::new(), |b| format!(" · blocked {b}")));
                }
                bad.extend(s.trouble(now));
            }
            Err(e) => bad.push(e),
        }
        match self.json("/api/v2/ops") {
            Ok(o) if !o["items"].is_array() => bad.push("screen: could not read the checks".into()),
            Ok(o) => for i in o["items"].as_array().into_iter().flatten().filter(|i| i["level"] == "red" || i["level"] == "yellow") {
                let t = format!("{} {} — {}", i["section"].as_str().unwrap_or(""), i["label"].as_str().unwrap_or(""), i["detail"].as_str().unwrap_or(""));
                if i["level"] == "red" { bad.push(t) } else { println!("note {t}") }
            },
            Err(e) => bad.push(format!("screen: {e}")),
        }
        match self.json("/api/health/full") { Ok(h) if !h["trades_today"]["count"].is_number() => bad.push(format!("screen: could not read the closed trades {}", h["trades_error"])), Ok(h) => println!("closed trades in 24 hours {} ${}", h["trades_today"]["count"], h["trades_today"]["pnl_usd"]), Err(e) => bad.push(format!("screen: {e}")) }
        match run(Command::new("df").args(["-k", "/"])).and_then(|t| free_gb(&t)) {
            Ok(g) => { println!("free disk space of the Mac {g:.0}GB"); if g < DISK_GB { bad.push(format!("free disk space of the Mac {g:.1}GB — below {DISK_GB:.0}GB Docker may stop. Empty rust/target of finished working folders first")) } }
            Err(e) => bad.push(format!("could not measure the Mac's disk — {e}")),
        }
        // 맥이 깬 직후에는 상태가 잠깐 낡아 보인다(안내일 뿐 — 못 읽으면 안내만 빠진다)
        let woke = run(Command::new("sysctl").args(["-n", "kern.waketime"])).ok().and_then(|s| s.split("sec = ").nth(1)?.split(',').next()?.trim().parse::<f64>().ok());
        if let Some(m) = woke.map(|t| (now - t) / 60.0).filter(|m| (0.0..15.0).contains(m)) { println!("the Mac woke up {m:.0} minutes ago — wait 15 minutes, then look again") }
        Ok(bad)
    }
}

/// 이보다 적게 남으면 실패. 12-27: 끝난 작업 폴더들의 빌드 결과물 24GB 로 4GB 까지 내려갔는데 아무도 몰랐다.
pub const DISK_GB: f64 = 10.0;
/// Free space (GB) in the answer of `df -k` — the fourth field.
pub fn free_gb(df: &str) -> Res<f64> { df.lines().nth(1).and_then(|l| l.split_whitespace().nth(3)?.parse::<f64>().ok()).map(|k| k / 1048576.0).ok_or_else(|| format!("could not read the answer of df: {df:?}")) }

/// Several JSON values written one after another.
pub fn stream(s: &str) -> Res<Vec<Value>> { serde_json::Deserializer::from_str(s).into_iter().collect::<Result<_, _>>().map_err(|e| format!("state or spec file: {e}")) }
/// 두 자리 넘는 숫자를 # 로 — 시각·가격만 다른 같은 줄을 묶는다.
fn mask(l: &str) -> String {
    let (mut out, mut c) = (String::new(), l.chars().peekable());
    while let Some(x) = c.next() {
        if x.is_ascii_digit() && c.peek().is_some_and(char::is_ascii_digit) { while c.peek().is_some_and(char::is_ascii_digit) { c.next(); } out.push('#') } else { out.push(x) }
    }
    out.chars().take(200).collect()
}
pub fn plan(names: &[String]) -> Res<Vec<&'static str>> {
    if names.is_empty() { return Err(format!("a service name is needed: {} | all", SERVICES.join(" "))) }
    if let Some(x) = names.iter().find(|n| *n != "all" && !SERVICES.contains(&n.as_str())) { return Err(format!("unknown service {x} — {} | all", SERVICES.join(" "))) }
    let has = |s: &str| names.iter().any(|n| n == s || n == "all");
    let trade = TRADE.iter().any(|s| has(s));
    Ok(SERVICES.into_iter().filter(|s| has(s) || (trade && TRADE.contains(s))).collect())
}

/// 마지막 원장 백업이 새것이고, 풀리고, 온전한가. 반환 = 한 줄 요약.
pub fn backup_check(dir: &Path, now: f64, hours: f64) -> Res<String> {
    let mut l: Vec<PathBuf> = crate::ls(dir)?.into_iter().filter(|p| p.to_string_lossy().ends_with(".tar.gz")).collect();
    l.sort();
    let last = l.last().ok_or_else(|| format!("{}: not one backup", dir.display()))?;
    let name = last.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let at = std::fs::metadata(last).and_then(|m| m.modified()).map_err(|e| format!("{name}: {e}"))?.duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let age = (now - at) / 3600.0;
    if age > hours { return Err(format!("the last backup {name} is {age:.0} hours old — the daily one (at-jobs backup of the scheduler) has stopped")) }
    let tmp = std::env::temp_dir().join(format!("at_ops_backup_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let r = run(Command::new("tar").arg("-xzf").arg(last).arg("-C").arg(&tmp)).and_then(|_| {
        ["trades.db", "paper_state.db"].iter().map(|f| {
            let e = |x: rusqlite::Error| format!("{name}, {f}: {x}");
            let c = rusqlite::Connection::open_with_flags(tmp.join(f), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(e)?;
            let ok: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(e)?;
            if ok != "ok" { return Err(format!("{name}: {f} is broken: {ok}")) }
            let n: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {}", if *f == "trades.db" { "trades" } else { "paper_state" }), [], |r| r.get(0)).map_err(e)?;
            if n == 0 { return Err(format!("{name}: {f} has not one row")) }
            Ok(format!("{f} {n} rows"))
        }).collect::<Res<Vec<_>>>()
    });
    std::fs::remove_dir_all(&tmp).ok();      // 임시 폴더 — 남아도 판정은 같다
    Ok(format!("{name} · {age:.1} hours ago · {} · kept {}", r?.join(" · "), l.len()))
}
