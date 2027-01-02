//! Deploy and operating checks — calls docker, curl and git on the Mac. State is read from the state files in the containers and from the screen addresses (the images have no python or sqlite3).
use crate::{run, Res};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Operating services = the list of docker-compose.yml (a test compares them). The order is the order of starting: trading starts after the desk has written the engine specs anew.
pub const SERVICES: [&str; 9] = ["rustdesk", "marketdata", "rustbot", "rustguard", "dashboard", "scheduler", "messenger", "liqcollector", "obcollector"];
/// Three that share one program (at-bot) — with new code in only one of them, specs and engines would not fit.
const TRADE: [&str; 3] = ["rustdesk", "rustbot", "rustguard"];
const PROJECT: &str = "autotrader-prod";
/// Not code — uncommitted, it does not stop a deploy.
const NOT_CODE: [&str; 5] = ["docs/", ".claude/", "ROADMAP", "RESTART_", "HISTORY"];
pub fn is_code(path: &str) -> bool { !NOT_CODE.iter().any(|n| path.starts_with(n)) }
/// Error lines of a log. Our programs write no level.
const ERR: [&str; 25] = ["오류", "panicked", "실패", "불일치", "못 받음", "잃음", "안 옴", "안 됨", "데이터 공백", "가격 없음", "한 다리만", "상태 파일:", "refused", "failed", "timed out", "does not match",
    "error", "not received", "lost", "did not arrive", "did not work", "data gap", "no price", "one leg only", "state file:"];      // M106: English words one for one with the Korean ones above (both stay while logs of the last day are still Korean). Not "mismatch": marketdata prints `snapshot Copied { … mismatch: [] }` every day — a real one is worded "does not match"
/// Lines known to be harmless: Binance's permission answer · name lookup right after a start (it tries again by itself).
const BENIGN: [&str; 2] = ["-2015", "Temporary failure in name resolution"];

/// The tag of an image put up by a deploy that did not get to the end.
fn failed(s: &str) -> String { format!("{PROJECT}-{s}:failed") }
pub fn container(svc: &str) -> String { format!("{PROJECT}-{svc}-1") }
pub fn errors(log: &str) -> Vec<&str> { log.lines().filter(|l| ERR.iter().any(|w| l.contains(w)) && !BENIGN.iter().any(|w| l.contains(w))).collect() }

/// How many seconds to wait to keep clear of a 2h bar close and the minute after it — minutes = how long the work takes.
pub fn wait_s(now: f64, minutes: f64) -> f64 {
    let past = now.rem_euclid(7200.0);
    if past < 60.0 { 60.0 - past } else if 7200.0 - past < minutes * 60.0 { 7260.0 - past } else { 0.0 }
}

/// now, sleep = tests put a fake clock in.
pub struct Ops<'a> { pub root: PathBuf, pub docker: String, pub curl: String, pub web: String, pub now: &'a dyn Fn() -> f64, pub sleep: &'a dyn Fn(f64) }

struct State { up: bool, health: String, restarts: i64, started: String }
/// One engine seat: only those whose spec says to run in Rust. Null without a state file.
pub struct Seat { pub name: String, pub v: Value }
impl Seat {
    /// Did this program write this state within the last minute?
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
    /// (HTTP code, body)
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

    // ── reading ──
    /// Closed trades of all engines but the judgement ledgers, as the screen gives them: (engine, trade).
    fn trades(&self, period: &str) -> Res<Vec<(String, Value)>> {
        if !["7d", "30d", "90d", "since_isolation", "all"].contains(&period) { return Err(format!("{period}: 7d, 30d, 90d, since_isolation or all")) }
        let all = self.json(&format!("/api/v2/engines?period={period}"))?;
        let mut out = vec![];
        for e in all["engines"].as_array().filter(|l| !l.is_empty()).ok_or("the screen names no engine")? {
            let name = e["engine"].as_str().ok_or("an engine without a name")?;
            let d = self.json(&format!("/api/v2/engines/{name}?period={period}"))?;
            if !d["judge"].is_null() { continue }      // a judgement ledger of the language model: its trades are looked at on the day of its verdict, not before
            out.extend(d["trades"].as_array().ok_or_else(|| format!("{name}: no list of trades"))?.iter().map(|t| (name.to_string(), t.clone())));
        }
        Ok(out)
    }
    /// The same as text, newest first. A field that is missing is an error, no blank.
    pub fn closed(&self, period: &str) -> Res<Vec<String>> {
        let mut out: Vec<(String, String)> = vec![];
        for (name, t) in self.trades(period)? {
            let s = |k: &str| t[k].as_str().ok_or_else(|| format!("{name}: a trade without {k}"));
            let n = |k: &str| t[k].as_f64().ok_or_else(|| format!("{name}: a trade without {k}"));
            out.push((s("closed_at")?.into(), format!("{} ← {} {name} {} {} · ${:.2} · {:+.2} $ ({:+.2}%) · {}", s("closed_at")?, s("opened_at")?, s("symbol")?, t["side"].as_str().unwrap_or("-"), n("size_usd")?, n("pnl_usd")?, n("pnl_pct")?, t["reason"].as_str().unwrap_or("no reason recorded"))));
        }
        out.sort_by(|a, b| b.cmp(a));
        let mut l: Vec<String> = out.into_iter().map(|x| x.1).collect();
        if l.is_empty() { l.push("no trade was closed in this span".into()) }
        Ok(l)
    }
    /// What the fills cost against the market (fills.rs). Trades it cannot hold beside one market are counted, not hidden.
    pub fn costs(&self, period: &str, open: &mut dyn FnMut(at_data::venue::Place, &str, i64) -> Res<f64>) -> Res<Vec<String>> {
        let (specs, mut l, mut left) = (self.seats()?.specs, vec![], BTreeMap::<String, usize>::new());
        for (name, t) in self.trades(period)? {
            match specs.get(&name).and_then(|s| crate::fills::place(s, t["symbol"].as_str()?)) {
                Some((p, coin)) => l.push(crate::fills::cost(&name, &t, &mut |at| open(p, coin, at))?),
                None => *left.entry(name).or_default() += 1,
            }
        }
        let mut out = if l.is_empty() { vec!["no trade to measure in this span".into()] } else { [vec![crate::fills::HEAD.to_string()], crate::fills::table(&l)].concat() };
        out.extend(left.iter().map(|(n, k)| format!("not measured (two legs, stocks, or no spec): {n} {k}")));
        Ok(out)
    }
    fn state(&self, svc: &str) -> Res<State> {
        let s = self.dk(&["inspect", "-f", "{{.State.Status}} {{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}} {{.RestartCount}} {{.State.StartedAt}}", &container(svc)])?;
        let [st, h, n, at] = s.split_whitespace().collect::<Vec<_>>()[..] else { return Err(format!("{svc}: odd answer of docker inspect: {s}")) };
        Ok(State { up: st == "running", health: h.into(), restarts: n.parse().map_err(|_| format!("{svc}: restart count {n}"))?, started: at.into() })
    }
    /// Standard output and error output together.
    fn log(&self, name: &str, since: &str) -> Res<String> {
        let o = Command::new(&self.docker).args(["logs", name, "--since", since]).stdin(Stdio::null()).output().map_err(|e| format!("docker: {e}"))?;
        let s = String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned();
        if o.status.success() { Ok(s) } else { Err(format!("could not read the log of {name}: {}", s.trim())) }
    }
    pub fn seats(&self) -> Res<Seats> {
        let (mut specs, mut st, mut desk) = (BTreeMap::new(), BTreeMap::new(), Value::Null);
        // Specs must be there, and a state file not there yet shows as 'no state file'. There but unreadable is an error
        for v in stream(&self.inside("rustdesk", "cd /app/data && cat rust/*.spec.json && for f in manual/manual.spec.json rust/*.status.json manual/manual.status.json desk.status.json; do [ ! -e $f ] || cat $f || exit 1; done")?)? {
            if v.get("held").is_some() { desk = v }
            else if let Some(e) = v["engine"].as_str() { st.insert(e.to_string(), v); }
            else if let Some(n) = v["name"].as_str() { specs.insert(n.to_string(), v); }
            else { return Err(format!("state or spec files of an unknown owner: {}", v.to_string().chars().take(120).collect::<String>())) }
        }
        let all = specs.iter().filter(|(_, s)| s["runtime"].as_str().is_none_or(|r| r == "rust")).map(|(n, _)| Seat { name: n.clone(), v: st.remove(n).unwrap_or(Value::Null) }).collect();
        Ok(Seats { all, desk, specs })
    }
    /// What must be equal before and after a deploy: capital · holdings (stocks too). The screen server reads them from the ledger.
    /// (coin capital, interest in it — None from a screen of before 2026-12-31, holdings)
    fn book(&self) -> Res<(f64, Option<f64>, Vec<String>)> {
        let (r, h) = (self.json("/api/reconciliation")?, self.json("/api/health/full")?);
        if let Some(e) = r["trades_error"].as_str().or(h["positions_error"].as_str()) { return Err(e.into()) }
        let mut l: Vec<String> = r["active_positions_db"].as_array().ok_or("could not read the ledger's holdings")?.iter().map(|p| Some(format!("{} {} ${:.2}", p["engine"].as_str()?, p["symbol"].as_str()?, p["size_usd"].as_f64()?))).collect::<Option<_>>().ok_or("a holding of the ledger has an empty field")?;
        l.extend(h["positions"].as_array().ok_or("could not read the holdings")?.iter().map(|p| p["symbol"].as_str().map(String::from).ok_or("a holding has no symbol")).collect::<Result<Vec<_>, _>>()?);
        l.sort();
        Ok((r["risk_capital"].as_f64().ok_or("could not read the capital")?, r["interest"].as_f64(), l))
    }

    // ── deploy ──
    pub fn wait(&self, minutes: f64) {
        loop {
            let s = wait_s((self.now)(), minutes);
            if s <= 0.0 || crate::stopped() { return }
            println!("waiting {s:.0} s to keep clear of the 2-hour bar close");
            (self.sleep)(s);
        }
    }
    fn git(&self, a: &[&str]) -> Res<String> { run(Command::new("git").args(a).current_dir(&self.root)) }
    /// Build → keep clear of a bar close → back up the ledger → desk (specs) → the rest → check. Returns = the list of problems (empty = pass).
    pub fn release(&self, names: &[String]) -> Res<Vec<String>> {
        let svcs = plan(names)?;
        let dirty: Vec<String> = self.git(&["status", "--porcelain", "--no-renames"])?.lines().filter(|l| l.get(3..).is_none_or(is_code)).take(10).map(String::from).collect();
        if !dirty.is_empty() { return Err(format!("there is code that is not committed — only committed code is released:\n{}", dirty.join("\n"))) }
        let sha = self.git(&["rev-parse", "HEAD"])?.trim().to_string();
        println!("release {}: {}", &sha[..8], svcs.join(" → "));
        let built = format!("{}Z", &at_runtime::replay::iso_naive(((self.now)() * 1e6) as i64)[..19]);
        let dc = |a: &[&str]| -> Res<String> {
            run(Command::new(&self.docker).args(["compose", "-p", PROJECT, "--env-file", ".env.prod"]).args(a).current_dir(&self.root).env("GIT_SHA", &sha).env("BUILD_TIME", &built))
        };
        // The name to go back to: the image running now is tagged :prev. It must be done before the build — once a new build takes :latest, the old image without a name is deleted on the spot (containerd store)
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
            // Those replaced up to here are not a version to go back to → they get a mark so that the next deploy does not move :prev to them
            let lost: Vec<String> = svcs[..=i].iter().filter_map(|s| self.dk(&["inspect", "-f", "{{.Image}}", &container(s)]).and_then(|x| self.dk(&["tag", x.trim(), &failed(s)])).err().map(|e| format!("{s}: {e}"))).collect();
            return Err(if lost.is_empty() { e } else { format!("{e} · could not tag the failed image ({}) — check :prev before the next release", lost.join(" · ")) })
        }
        for s in &svcs { if let Err(e) = self.dk(&["rmi", &failed(s)]) { if !e.to_lowercase().contains("no such image") { println!("{s}: could not take the tag of the failed release off — {e}") } } }
        if svcs.len() == SERVICES.len() { self.retire()? }      // an old service gone from the wiring is stopped after all new ones are up
        let up = (self.now)();
        let mut bad = self.settle_down(180.0);
        (self.sleep)((up + 60.0 - (self.now)()).max(0.0));      // counted late enough to see one that dies right after starting
        for s in &svcs { bad.extend(self.check(s, &sha).unwrap_or_else(|e| vec![e])) }
        bad.extend(self.config_gap());
        bad.extend(self.web_ok());
        match (before, self.book()) {
            // the interest of the day is written once in 24 hours, also in the middle of a release (2026-12-31): it is no trade
            (Ok(a), Ok(b)) if a.2 == b.2 && (b.0 - a.0 - a.1.zip(b.1).map_or(0.0, |(a, b)| b - a)).abs() < 0.01 => println!("capital ${:.2} · holdings in the ledger and on the screen [{}] — the same before and after", b.0, b.2.join(", ")),
            (Ok(a), Ok(b)) => bad.push(format!("capital or holdings differ before and after (check whether a trade closed or opened in between): ${:.2} {:?} → ${:.2} {:?}", a.0, a.2, b.0, b.2)),
            (a, b) => bad.push(format!("could not compare capital and holdings before and after: {}", a.err().or(b.err()).unwrap_or_default())),
        }
        Ok(bad)
    }
    /// Has the new desk written all specs? Waits until they equal those made apart with the same program. An error when an engine's spec cannot be made.
    fn specs_written(&self) -> Res<()> {
        let until = (self.now)() + 180.0;
        let want = loop {
            match self.inside("rustdesk", "rm -rf /tmp/specs && at-bot spec --config /app/config.yaml --data /app/data --out /tmp/specs --specs-only true >&2 && cat /tmp/specs/*.spec.json") {
                Ok(s) => break stream(&s)?,
                Err(e) if (self.now)() > until => return Err(e),
                Err(_) => (self.sleep)(10.0),      // a container just started — when the time is up the reason is returned above
            }
        };
        loop {
            let have = match self.seats() { Ok(s) => s.specs, Err(e) if (self.now)() > until => return Err(e), Err(_) => { (self.sleep)(5.0); continue } };      // a desk just started — looked at again while there is time
            let left: Vec<&str> = want.iter().filter_map(|w| { let n = w["name"].as_str().unwrap_or("a spec without a name"); (have.get(n) != Some(w)).then_some(n) }).collect();
            if left.is_empty() { break }
            if (self.now)() > until { return Err(format!("could not be written: {}", left.join(", "))) }
            (self.sleep)(5.0);
        }
        let log = self.log(&container("rustdesk"), &self.state("rustdesk")?.started)?;
        log.lines().find(|l| l.contains("오류") || l.contains("error")).map_or(Ok(()), |l| Err(l.into()))
    }
    /// Containers of this project that are not in the wiring (one-time ones left out).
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
    /// Until every engine is running and the desk holds all its duties. Returns = the problems left at the end.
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
        let e: Vec<&str> = errors(&log).into_iter().filter(|l| !l.contains("marketdata:8090")).collect();      // the seconds in which the quote service, put up together, starts. If it lasts it shows in the engine states
        println!("{svc}: {} · started {} · error lines {}", s.health, s.started.get(..19).unwrap_or("?"), e.len());
        for l in e.iter().take(5) { println!("    {}", l.chars().take(200).collect::<String>()) }
        if !e.is_empty() { bad.push(format!("{svc}: error lines {}", e.len())) }
        Ok(bad)
    }
    /// Does the screen come up, and is control without a token refused (200 = anyone can press it · 503 = the server has no token, so even a stop does not work)?
    fn web_ok(&self) -> Vec<String> {
        [("GET", "/app/", 200), ("POST", "/api/risk/state?state=x", 401)].iter().filter_map(|(m, p, want)| match self.http(m, p) {
            Ok((c, _)) if c == *want => { println!("{m} {p} = {c}"); None }
            Ok((c, _)) => Some(format!("{m} {p} = {c} (must be {want})")),
            Err(e) => Some(format!("{m} {p}: {e}")),
        }).collect()
    }

    // ── takeover drill ──
    /// Stops rustbot for 90 s: does rustguard take over stops and exits and hand them back? Even when a signal comes, rustbot is started again.
    pub fn drill(&self) -> Res<Vec<String>> {
        self.wait(8.0);
        if crate::stopped() { return Err("stop signal — nothing is done".into()) }
        let coin = |s: &Seats, who: &str, st: &str| -> BTreeSet<String> { s.all.iter().filter(|e| e.v["equity"] != true && e.at(who, st, (self.now)())).map(|e| e.name.clone()).collect() };      // stocks decide once a day, so there is nothing to take over
        let mine = coin(&self.seats()?, "rust", "running");
        if mine.is_empty() { return Err("there is no engine that rustbot is running".into()) }
        let bot = container("rustbot");
        let during = self.dk(&["stop", &bot]).and_then(|_| { (self.sleep)(90.0); self.seats() });
        self.dk(&["start", &bot]).map_err(|e| format!("could not start rustbot again — by hand `docker start {bot}`: {e}"))?;
        let took = coin(&during?, "rustguard", "covering");
        println!("taken over while it was stopped {}/{}", took.len(), mine.len());
        let mut bad: Vec<String> = mine.difference(&took).map(|e| format!("not taken over {e}")).collect();
        bad.extend(self.settle_down(180.0));      // a seat that did not come back has another owner than rust and is caught here
        Ok(bad)
    }

    // ── looking ──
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
    /// The config is baked into each image → putting up trading alone leaves the scheduled jobs (parity watch) and the screens on the old config. Returns = services whose config differs from the desk's.
    fn config_gap(&self) -> Vec<String> {
        // config/private.yaml (M107.2) is hashed too when the image has it — `ls` prints nothing in the public shape
        let sum = |s: &str| self.inside(s, "sha256sum /app/config.yaml $(ls /app/config/private.yaml 2>/dev/null)").and_then(|t| { let h: Vec<&str> = t.lines().filter_map(|l| l.split_whitespace().next()).collect(); if !h.is_empty() && h.iter().all(|h| h.len() == 64) { Ok(h.join(" ")) } else { Err(format!("odd config hash: {t:?}")) } });
        let desk = match sum("rustdesk") { Ok(h) => h, Err(e) => return vec![format!("rustdesk: could not look at the config — {e}")] };
        ["rustbot", "rustguard", "scheduler", "dashboard"].iter().filter_map(|s| match sum(s) { Ok(h) if h == desk => None, Ok(_) => Some(format!("{s}: its config.yaml differs from the desk's — released with it")), Err(e) => Some(format!("{s}: could not look at the config — {e}")) }).collect()
    }
    /// Containers → engines → the check items of the screen (red and yellow). With the screen dead, the first two still come.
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
        // Right after the Mac wakes the states look stale for a moment (only a note — if it cannot be read, just the note is missing)
        let woke = run(Command::new("sysctl").args(["-n", "kern.waketime"])).ok().and_then(|s| s.split("sec = ").nth(1)?.split(',').next()?.trim().parse::<f64>().ok());
        if let Some(m) = woke.map(|t| (now - t) / 60.0).filter(|m| (0.0..15.0).contains(m)) { println!("the Mac woke up {m:.0} minutes ago — wait 15 minutes, then look again") }
        Ok(bad)
    }
}

/// Failed when less than this is left. 12-27: the build results of finished working folders, 24 GB, had taken it down to 4 GB and nobody knew.
pub const DISK_GB: f64 = 10.0;
/// Free space (GB) in the answer of `df -k` — the fourth field.
pub fn free_gb(df: &str) -> Res<f64> { df.lines().nth(1).and_then(|l| l.split_whitespace().nth(3)?.parse::<f64>().ok()).map(|k| k / 1048576.0).ok_or_else(|| format!("could not read the answer of df: {df:?}")) }

/// Several JSON values written one after another.
pub fn stream(s: &str) -> Res<Vec<Value>> { serde_json::Deserializer::from_str(s).into_iter().collect::<Result<_, _>>().map_err(|e| format!("state or spec file: {e}")) }
/// Numbers of more than two digits → # — groups lines that differ only in time or price.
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
    Ok(SERVICES.into_iter().filter(|s| has(s) || (trade && (TRADE.contains(s) || *s == "scheduler"))).collect())      // the parity watch in the scheduler replays with its own at-bot: left behind, it holds the old code against the new trades
}

/// Is the last ledger backup new, can it be unpacked, is it whole? Returns = a one-line summary.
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
    std::fs::remove_dir_all(&tmp).ok();      // a temp folder — if it stays the verdict is the same
    Ok(format!("{name} · {age:.1} hours ago · {} · kept {}", r?.join(" · "), l.len()))
}
