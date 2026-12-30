//! at-ops — 결산·배포·점검·시험 도구. 맥(호스트)에서 돈다. 마지막 줄 = 판정, 종료 코드 0/1.
//!   at-ops settle [--reuse|--full] [--no-fetch] [--start 2020-01-01] [--eq-start 2015-01-02] [--end 날짜] [--out 폴더] [--bot 실행 파일]
//!     --reuse = 재생하지 않고 집계·화면만 · --full = 이어 돌리지 않고 처음부터(과거 자료를 고쳤을 때) · --no-fetch = 자료를 받지 않고 있는 것으로
//!     --out = 결과를 이 폴더의 results/settlement · reports 에(기본 = 저장소)
//!   at-ops release <서비스…>|all      빌드 → 봉 마감 피하기 → 원장 백업 → 데스크(명세) → 나머지 → 확인. 커밋 안 된 코드가 있으면 멈춘다
//!   at-ops status                     컨테이너 · 엔진마다 상태 · 화면의 점검 항목(빨강 = 실패)
//!   at-ops logs [15m]                 컨테이너마다 오류 줄(같은 줄은 묶음)
//!   at-ops drill                      rustbot 을 90초 멈춰 rustguard 가 이어받고 돌려주는지
//!   at-ops clock [상황…|all]         봉 마감 에뮬레이터: 시계를 다음 마감 직전으로 옮긴 임시 컨테이너에서 지금 폴더의 코드를 돌린다(상황 하나 약 7분, 운영은 읽기만). daily(기본) · bar2h · daily_late · daily_missing · daily_guard · stocks(주식 일봉 — 켜진 엔진이 있는 시장마다 한 번, 리허설할 수 없는 시장은 실패). load=<수> = 자정에 운영 엔진을 그만큼 베껴 함께 돌린다(부하 시험). with=<yaml> = 사본의 설정에만 그 파일을 겹친다(아직 안 켠 전략을 켜 보기 — 절·비중·지갑 몫). 예: at-ops lock at-ops clock all
//!   at-ops screen [주소…] [--base http://127.0.0.1:8000] [--secs 15] [--out results/render]   화면 점검: 화면 여섯을 넓은 폭·휴대폰 폭으로 열어 오류·넘침·코드 값을 찾고 그림을 남긴 뒤, 관제판의 값이 따라 바뀌는지·종목과 주기를 바꾸면 칸들이 같이 바뀌는지 본다. 주소를 주면 그 화면만(관제판의 시간차 점검은 건너뜀). 읽기만 한다
//!   at-ops hook guard|save|open   Claude Code 훅(.claude/hooks/run.sh 가 부른다): live 전환·사이징을 바꾸려 하면 사용자에게 묻기 · 세션 기록 남기기 · 새 세션에 넣기
//!   at-ops backup-check               마지막 원장 백업이 새것이고 풀리고 온전한지
//!   at-ops wait [6]                   2시간봉 마감과 겹치지 않을 때까지(걸릴 분)
//!   at-ops lock [--first] <명령…>     이 맥에서 한 번에 하나 — 차례·봉 마감 피하기·느긋하게(시험·빌드·결산은 늘 이것으로). --first = 배포 길
//!   at-ops tests [--side 4]           Rust 시험 전부만(묶음을 여럿씩 함께). 기록 = results/gate/tests. 예: at-ops lock at-ops tests
//!   at-ops gate                       Rust 시험 전부 → 결산 → 앞 결산과 거래 단위 비교. 예: at-ops lock --first at-ops gate
//!   at-ops mutate <목록.yaml> --tests a,b [--only 3,7]      한 곳씩 망가뜨려 시험이 잡는지. lock 으로 감싸지 않는다 — 항목마다 차례를 잡아 배포·검수가 사이에 들어온다. 화면 목록은 --tests webapp/src/….test.tsx, 실행 파일 안의 시험은 bin:at-bot
//!   at-ops tree                       작업 폴더마다 치워도 되는지(main 에 없는 커밋·커밋 안 된 것)
//!   at-ops tree add <폴더> [커밋]     담당에게 줄 사본: 커밋이 없으면 폴더 이름의 새 가지, 있으면 그 커밋만. 시세 자료·node_modules 는 본 폴더로 고리
//!   at-ops tree rm <폴더…>            치운다 — 하나라도 잃을 것이 있으면 아무것도 안 지운다
//!   at-ops trades <전> <후>           두 거래 목록(결산 json · 재생 jsonl)을 거래 단위로. 한쪽이 at-lab --trades 의 CSV 면 종목·방향·시각·가격만(크기·손익은 기준이 달라 안 견준다)
//!   at-ops watchdog [--env 파일] [--limit 240]   맥 지킴이 한 번(launchd 가 부른다). 알림 설정 = 그 파일(기본 ~/.config/auto_trader/watchdog.env), 없으면 보관함에 쌓기만. --limit 초 안에 못 끝나면 스스로 끝낸다
//!   at-ops watchdog --check [--root 저장소]   살리지도 알리지도 않고 보기만(--root 를 주면 원장 백업까지)
//! 어디서나 --root 저장소(기본 = 지금 폴더에서 위로 찾는다).
use at_jobs::alerts;
use at_ops::{clock, hook, screen, settle, stack, tools, tree, watchdog, Res};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

struct Args { flags: HashMap<String, String>, rest: Vec<String> }
/// on = 값이 없는 것, val = 값이 있는 것. 모르는 이름은 거부한다 — 잘못 친 --full 이 조용히 무시되지 않게.
fn args(a: &[String], on: &[&str], val: &[&str]) -> Res<Args> {
    let (mut out, mut it) = (Args { flags: HashMap::new(), rest: vec![] }, a.iter());
    while let Some(x) = it.next() {
        match x.strip_prefix("--") {
            Some(k) if on.contains(&k) => { out.flags.insert(k.into(), String::new()); }
            Some(k) if val.contains(&k) || k == "root" => { out.flags.insert(k.into(), it.next().ok_or_else(|| format!("{x} 값 없음"))?.clone()); }
            Some(_) => return Err(format!("모르는 인자 {x}")),
            None => out.rest.push(x.clone()),
        }
    }
    Ok(out)
}

fn cmd_settle(a: &[String]) -> Res<()> {
    let a = args(a, &["reuse", "full", "no-fetch"], &["start", "eq-start", "end", "out", "bot"])?;
    if let Some(x) = a.rest.first() { return Err(format!("모르는 인자 {x}")) }
    let get = |k: &str, d: &str| a.flags.get(k).cloned().unwrap_or(d.into());
    let on = |k: &str| a.flags.contains_key(k);
    let root = at_ops::root(a.flags.get("root"))?;
    let data = std::env::var("AT_DATA_ROOT").map_or(root.join("data"), PathBuf::from);
    let to = a.flags.get("out").map_or(root.clone(), PathBuf::from);
    let (raw, now) = (to.join("results/settlement"), at_ops::now_s());
    if !on("reuse") {
        let cfg = at_runtime::yaml::config(&root.join("config.yaml"))?;
        let (coins, stocks) = settle::strategies(&cfg)?;
        if !on("no-fetch") { settle::feed::refresh(&root, &data, &cfg, &coins, &get("start", "2020-01-01"))? }
        let minute_end = settle::feed::minute_end(&data, &cfg)?;
        if let Some(d) = minute_end.map(|e| settle::feed::age_days(e, now)).filter(|d| *d > 2.0) { eprintln!("⚠️ 1분봉이 {d:.1}일 전에서 끝남 — 손절을 1분봉으로 보는 전략은 거기까지만 돈다") }
        let store_end = settle::feed::store_end(&data, &cfg, &coins)?;
        if let Some(e) = store_end.filter(|e| settle::feed::age_days(*e, now) > 1.0) { eprintln!("⚠️ 시세 저장소의 사본이 {} UTC 에서 끝남(날마다 00:15 UTC 에 늘어난다) — 그것으로 신호를 보는 전략은 거기까지만 돈다", at_runtime::replay::iso_naive(e)) }
        let bot = match a.flags.get("bot") { Some(b) => b.into(), None => settle::run::build(&root, "at-bot")? };
        let (start, eq_start, end, code) = (get("start", "2020-01-01"), get("eq-start", "2015-01-02"), get("end", &settle::today(now)), settle::run::code_hash(&root)?);
        settle::run::all(&settle::run::Job { root: &root, data: &data, raw: &raw, bot: &bot, start: &start, eq_start: &eq_start, end: &end, full: on("full"), fetch: !on("no-fetch"), jobs: None, minute_end, store_end, code: &code }, &coins, &stocks, &cfg)?;
    }
    println!("{}", settle::collect(&root, &data, &raw, &to.join("reports"), now)?);
    Ok(())
}

fn list(s: &str) -> Vec<String> { s.split(',').filter(|x| !x.is_empty()).map(String::from).collect() }
/// 문제 목록 → 마지막 줄.
fn verdict(bad: Vec<String>) -> Res<()> { if bad.is_empty() { println!("verdict: pass"); Ok(()) } else { Err(format!("{}\n    {}", bad.len(), bad.join("\n    "))) } }

/// 알림 설정 파일에서 웹훅 주소와 채널만(환경 변수가 이미 있으면 그것).
fn load_env(f: &Path) -> Res<()> {
    let t = std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
    for (k, v) in t.lines().filter_map(|l| l.trim().split_once('=')).filter(|x| ["DISCORD_WEBHOOK_URL", "NOTIFY_CHANNELS"].contains(&x.0)) { if std::env::var_os(k).is_none() { std::env::set_var(k, v.trim().trim_matches(['"', '\''])) } }
    Ok(())
}
/// 되살리는 일이 먼저고 알림을 보내는 것은 마지막이다. root = --check 에서 백업을 볼 저장소.
fn cmd_watchdog(root: Option<&Path>, env: Option<&Path>, limit: u64, check: bool) -> Res<i32> {
    let home = PathBuf::from(std::env::var("HOME").map_err(|_| "HOME 없음")?);
    let (dir, now) = (home.join(".cache/auto_trader_watchdog"), &at_ops::now_s as &dyn Fn() -> f64);
    let mail = dir.join("alert_outbox");
    // launchd 의 PATH 에는 두 프로그램이 없다
    let path = format!("{}:/opt/homebrew/bin:/usr/local/bin", std::env::var("PATH").unwrap_or("/usr/bin:/bin".into()));
    let which = |n: &str| path.split(':').map(|d| format!("{d}/{n}")).find(|p| Path::new(p).exists()).unwrap_or(n.into());
    let dog = watchdog::Dog { docker: which("docker"), orbctl: which("orbctl"), df: which("df"), dir, pause: home.join(".at_orbstack_paused"), now, sleep: &at_ops::nap, tell: &|lv, text| alerts::put(&mail, now(), "watchdog", lv, text) };
    if check {
        println!("{}", dog.look());
        if let Some(r) = root { println!("원장 백업 {}", stack::backup_check(&r.join("reports/db_backup"), now(), 50.0).unwrap_or_else(|e| e)) }
        return Ok(0)
    }
    {
        let (log, mail) = (dog.dir.join("watchdog.log"), mail.clone());
        watchdog::end_by(std::time::Duration::from_secs(limit), move || {
            let msg = "맥 지킴이가 제시간에 못 끝나 스스로 끝냄 — 무언가 매달렸다(파일 권한·디스크·도커)";
            println!("{msg}");
            if let Err(e) = std::fs::File::options().append(true).create(true).open(&log).and_then(|mut f| std::io::Write::write_all(&mut f, format!("{} {msg}\n", at_runtime::replay::iso_naive(((at_ops::now_s() + 9.0 * 3600.0) * 1e6) as i64)).as_bytes())) { println!("{}: {e}", log.display()) }
            if let Err(e) = alerts::put(&mail, at_ops::now_s(), "watchdog", "error", msg) { println!("{e}") }
        });
    }
    let rc = dog.tick();
    load_env(&env.map_or(home.join(".config/auto_trader/watchdog.env"), Path::to_path_buf)).unwrap_or_else(|e| dog.log(&format!("알림 설정을 못 읽음 — 알림은 보관함에 쌓기만 한다: {e}")));
    let d = alerts::Discord::from_env();
    let post = |user: &str, lv: &str, text: &str| d.as_ref().map(|d| d.say(user, lv, text)).unwrap_or_default();
    match alerts::flush(&mail, now(), d.is_some().then_some(&post as alerts::Post)) {
        Ok(r) if r.sent + r.left + r.dropped > 0 => dog.log(&format!("알림: 보냄 {} · 남음 {} · 버림 {}", r.sent, r.left, r.dropped)),
        Ok(_) => {}
        Err(e) => dog.log(&e),
    }
    Ok(rc)
}

fn go(cmd: &str, a: &[String]) -> Res<()> {
    if cmd == "settle" { return cmd_settle(a) }
    if cmd == "lock" {      // 뒤의 명령은 그대로 넘긴다
        let first = a.first().is_some_and(|x| x == "--first");
        std::process::exit(tools::lock(&tools::lock_file()?, first, &a[first as usize..], tools::calm)?);
    }
    let a = args(a, &["check"], &["tests", "only", "env", "limit", "base", "secs", "out", "side"])?;
    let (flag, rest) = (|k: &str| a.flags.get(k).map_or("", String::as_str), &a.rest);
    let few = |n: usize| if rest.len() > n { Err(format!("모르는 인자 {}", rest[n])) } else { Ok(()) };
    if cmd == "trades" { few(2)?; let [x, y] = &rest[..] else { return Err("파일 둘을 준다".into()) }; let n = tools::compare(x.as_ref(), y.as_ref())?; return verdict(if n > 0 { vec![format!("다름 {n}")] } else { vec![] }) }
    if cmd == "wait" {
        few(1)?;
        let m = rest.first().map_or(Ok(6.0), |m| m.parse::<f64>()).ok().filter(|m| *m >= 0.0).ok_or("분을 준다")?;
        if m > 118.0 { return Err("2시간봉 사이(118분)보다 긴 일은 겹치지 않게 시작할 수 없다 — 나눠서 돌린다".into()) }
        stack::Ops::new(PathBuf::new()).wait(m);
        return Ok(());
    }
    if cmd == "watchdog" {      // launchd 길은 저장소를 열지 않는다
        few(0)?;
        let p = |k: &str| a.flags.get(k).map(Path::new);
        let limit = a.flags.get("limit").map_or(Ok(watchdog::LIMIT_S), |s| s.parse()).map_err(|_| "--limit 은 초")?;
        std::process::exit(cmd_watchdog(p("root"), p("env"), limit, a.flags.contains_key("check"))?);
    }
    let root = at_ops::root(a.flags.get("root"))?;
    let ops = || stack::Ops::new(root.clone());
    match cmd {
        "release" => verdict(ops().release(rest)?),
        "status" => { few(0)?; verdict(ops().status()?) }
        "logs" => { few(1)?; verdict(ops().logs(rest.first().map_or("15m", String::as_str))?) }
        "drill" => { few(0)?; at_runtime::live::catch_signals(); verdict(ops().drill()?) }
        "clock" => { at_runtime::live::catch_signals(); verdict(clock::go(&root, rest)?) }
        "screen" => {
            at_runtime::live::catch_signals();      // 끊어도 크롬과 임시 프로필을 치운다
            let base = a.flags.get("base").map_or("http://127.0.0.1:8000", String::as_str).trim_end_matches('/');
            let secs = a.flags.get("secs").map_or(Ok(15), |s| s.parse::<usize>()).ok().filter(|s| (5..=600).contains(s)).ok_or("--secs 는 5~600")?;
            let out = root.join(a.flags.get("out").map_or("results/render", String::as_str));
            let all: Vec<String> = if rest.is_empty() { screen::PAGES.map(String::from).to_vec() } else { rest.to_vec() };
            let mut bad = screen::pages(base, &all, &out, 4.0)?;
            println!("그림 = {}", out.display());
            if rest.is_empty() {
                let (b, unsure) = screen::board(base, secs)?;
                bad.extend(b);
                if bad.is_empty() && !unsure.is_empty() { return Err(format!("판정 불가(본 것은 통과) — {}", unsure.join(" · "))) }
            }
            verdict(bad)
        }
        "backup-check" => { few(0)?; println!("{}", stack::backup_check(&root.join("reports/db_backup"), at_ops::now_s(), 26.0)?); verdict(vec![]) }
        "tree" => {
            let at = |d: &String| std::path::absolute(d).map_err(|e| format!("{d}: {e}"));      // git 은 저장소 뿌리에서 돈다
            match rest.split_first() {
                None => println!("{}", tree::list(&root)?),
                Some((c, r)) if c == "add" && (1..=2).contains(&r.len()) => tree::add(&root, &at(&r[0])?, r.get(1).map(String::as_str))?,
                Some((c, r)) if c == "rm" => tree::rm(&root, r)?,
                _ => return Err("tree · tree add <폴더> [커밋] · tree rm <폴더…>".into()),
            }
            verdict(vec![])
        }
        "hook" => { few(1)?; std::process::exit(hook::go(&root, rest.first().map_or("", String::as_str), &mut std::io::stdin())) }
        "tests" => { few(0)?; let n = match flag("side") { "" => tools::SIDE, x => x.parse().map_err(|_| format!("--side 숫자가 아님 {x}"))? }; verdict(tools::suite(&root, &root.join("results/gate"), n)?) }
        "gate" => { few(0)?; verdict(tools::gate(&root, &std::env::current_exe().map_err(|e| e.to_string())?)?) }
        "mutate" => {
            few(1)?;
            let (f, tests) = (rest.first().ok_or("목록 파일을 준다")?, list(flag("tests")));
            if tests.is_empty() { return Err("--tests 로 돌릴 시험을 준다".into()) }
            let only = list(flag("only")).iter().map(|x| x.parse().map_err(|_| format!("--only {x}"))).collect::<Res<Vec<usize>>>()?;
            if std::env::var_os(tools::HELD).is_some() { return Err("mutate 는 lock 으로 감싸지 않는다 — 항목마다 스스로 차례를 잡는다".into()) }
            at_runtime::live::catch_signals();
            verdict(tools::mutate(&root, f.as_ref(), &tests, &only, std::time::Duration::from_secs(260), Some(&tools::lock_file()?))?)
        }
        _ => Err(format!("모르는 명령 {cmd} — 쓰는 법은 at-ops 만 치면 나온다")),
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if std::env::args().next().is_some_and(|p| Path::new(&p).file_name().is_some_and(|n| n == "curl")) {      // 에뮬레이터 컨테이너 안에서만 이 이름으로 불린다
        std::process::exit(clock::curl(&a).unwrap_or_else(|e| { eprintln!("{e}"); 1 }))
    }
    let Some(cmd) = a.first() else {
        eprintln!("{}", include_str!("main.rs").lines().take_while(|l| l.starts_with("//!")).map(|l| l.get(4..).unwrap_or("")).collect::<Vec<_>>().join("\n"));
        std::process::exit(2)
    };
    if let Err(e) = go(cmd, &a[1..]) { println!("verdict: fail {e}"); std::process::exit(1) }
}
