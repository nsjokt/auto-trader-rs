//! at-ops — settlement, release, check and test tool. Runs on the Mac (the host). Last line = the verdict, exit code 0/1.
//!   at-ops settle [--reuse|--full] [--no-fetch] [--start 2020-01-01] [--eq-start 2015-01-02] [--end date] [--out folder] [--bot program]
//!     --reuse = no replay, only the sums and the screen · --full = from the start instead of resuming (after past data was repaired) · --no-fetch = with the data that is there, nothing fetched
//!     --out = the results go to results/settlement and reports of this folder (default = the repository)
//!   at-ops settle --recheck [--out folder]   replays nothing: what each running strategy makes per trade in the last settlement — all years, the last two, this year, without its best trades, at 0.3% more cost
//!   at-ops release <service…>|all     build → keep clear of the bar close → ledger backup → desk (specs) → the rest → check. Stops when there is code that is not committed
//!   at-ops ship <service…>|all [--clock daily,stocks|none]   the whole way, unattended (about 45 minutes): screen tests → gate → rehearsal of those bar closes (default daily,stocks) → waits for a quiet moment → release → status → screen check. Stops at the first step that does not end well, or when HEAD moved since the tests. Not wrapped in lock
//!   at-ops status                     containers · state of each engine · the screen's checks (red = fail)
//!   at-ops logs [15m]                 error lines of each container (equal lines counted together)
//!   at-ops closed [7d|30d|90d|all]    the closed trades of every engine, newest first: size, P&L, why it closed (read from the running screen)
//!   at-ops costs [7d|30d|90d|since_isolation|all]   what the paper fills cost: every trade beside the price of the minute it was filled in, asked at the exchange (default since the wallets were separated, 2026-11-21 — the ledger before is not to be trusted; about a second a trade)
//!   at-ops ci                         after a push: is main on GitHub, and did its tests of that commit pass (waits up to an hour, pushes nothing)
//!   at-ops drill                      stops rustbot for 90 seconds: does rustguard take over and give back
//!   at-ops clock [situation…|all]     bar-close emulator: runs the code of this folder in temporary containers whose clock stands just before the next close (about 7 minutes a situation, operation is only read). daily (default) · bar2h · daily_late · daily_missing · daily_guard · stocks (stock daily bars — once for each market with an engine that is on; a market that cannot be rehearsed is a fail). load=<number> = that many copies of the operating engines run along at midnight (load test). with=<yaml> = the file is laid over the copy's config only (to try a strategy that is not on yet — section, share, wallet part). Example: at-ops lock at-ops clock all
//!   at-ops screen [address…] [--base http://127.0.0.1:8000] [--secs 15] [--out results/render]   screen check: opens the seven screens in desktop and phone width, looks for errors, too wide pages and code values and keeps pictures, then looks whether the board's values keep changing and whether all panels follow a new symbol or interval, and works the chart page with the mouse (drawings, replay, alerts, overlays, failing answers; nothing it does is saved). With addresses only those screens (/app/ and /app/chart with what is done on them). Reads only
//!   at-ops screen --lang [address…] [--base …]   every screen in English and Korean with everything unfolded: which texts stayed in the other language (about 3 minutes). Notes, headlines and reasons of the model stay as they were written
//!   at-ops hook guard|save|open       Claude Code hooks (called by .claude/hooks/run.sh): asks the user before live or sizing is changed · keeps the session record · puts it into a new session
//!   at-ops backup-check               is the last ledger backup new, does it unpack, is it whole
//!   at-ops wait [6]                   until it does not overlap a 2-hour bar close (minutes it will take)
//!   at-ops lock [--first] <command…>  one at a time on this Mac — takes turns, keeps clear of the bar close, runs at low priority (tests, builds and settlements always go through it). --first = the way for a release
//!   at-ops tests [--side 4]           only all Rust tests (several bundles at a time). Record = results/gate/tests. Example: at-ops lock at-ops tests
//!   at-ops test <crate> [--tests file,…] [name]   chosen tests: failures with their reason, and a fail when nothing ran (cargo calls a misspelt name passed). Example: at-ops test at-lab --tests sim funding
//!   at-ops gate                       all Rust tests → settlement → compared trade by trade with the last settlement. Example: at-ops lock --first at-ops gate
//!   at-ops mutate <list.yaml> --tests a,b [--only 3,7]      breaks one place at a time: do the tests catch it. Not wrapped in lock — it takes its turn for every entry, so a release or a review can come in between. For a screen list: --tests webapp/src/….test.tsx; tests inside a program: bin:at-bot
//!   at-ops tree                       for each working folder: may it be removed (commits not in main, changes not committed)
//!   at-ops tree add <folder> [commit] a copy for a worker: without a commit a new branch named after the folder, with one only that commit. Quote data and node_modules are links to the main folder
//!   at-ops tree rm <folder…>          removes them — if anything would be lost, nothing is deleted
//!   at-ops trades <before> <after>    two trade lists (settlement json · replay jsonl) trade by trade. If one is a CSV of at-lab --trades, only symbol, direction, time and price (size and P&L have another base and are not compared)
//!   at-ops watchdog [--env file] [--limit 240]   the Mac watchdog once (called by launchd). Alert settings = that file (default ~/.config/auto_trader/watchdog.env); without it alerts only pile up in the box. If it cannot finish within --limit seconds it ends itself
//!   at-ops watchdog --check [--root repository]   only looks, starts nothing and alerts nobody (with --root the ledger backup too)
//! Everywhere: --root repository (default = searched upwards from the present folder).
use at_jobs::alerts;
use at_ops::{chart, ci, clock, fills, hook, screen, settle, ship, stack, tools, tree, watchdog, Res};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

struct Args { flags: HashMap<String, String>, rest: Vec<String> }
/// on = names without a value, val = names with one. An unknown name is refused — so that a mistyped --full is not ignored in silence.
fn args(a: &[String], on: &[&str], val: &[&str]) -> Res<Args> {
    let (mut out, mut it) = (Args { flags: HashMap::new(), rest: vec![] }, a.iter());
    while let Some(x) = it.next() {
        match x.strip_prefix("--") {
            Some(k) if on.contains(&k) => { out.flags.insert(k.into(), String::new()); }
            Some(k) if val.contains(&k) || k == "root" => { out.flags.insert(k.into(), it.next().ok_or_else(|| format!("{x} has no value"))?.clone()); }
            Some(_) => return Err(format!("unknown argument {x}")),
            None => out.rest.push(x.clone()),
        }
    }
    Ok(out)
}

fn cmd_settle(a: &[String]) -> Res<()> {
    let a = args(a, &["reuse", "full", "no-fetch", "recheck"], &["start", "eq-start", "end", "out", "bot"])?;
    if let Some(x) = a.rest.first() { return Err(format!("unknown argument {x}")) }
    let get = |k: &str, d: &str| a.flags.get(k).cloned().unwrap_or(d.into());
    let on = |k: &str| a.flags.contains_key(k);
    let root = at_ops::root(a.flags.get("root"))?;
    let data = std::env::var("AT_DATA_ROOT").map_or(root.join("data"), PathBuf::from);
    let to = a.flags.get("out").map_or(root.clone(), PathBuf::from);
    let (raw, now) = (to.join("results/settlement"), at_ops::now_s());
    if on("recheck") {
        if a.flags.len() > 1 + usize::from(a.flags.contains_key("out")) + usize::from(a.flags.contains_key("root")) { return Err("--recheck only reads the last settlement — it goes with --out and --root alone".into()) }
        print!("{}", settle::recheck::table(&at_runtime::yaml::config(&root.join("config.yaml"))?, &raw, now)?);
        return Ok(())
    }
    if let (true, Some(k)) = (on("reuse"), ["full", "no-fetch", "start", "eq-start", "end", "bot"].iter().find(|k| on(k))) { return Err(format!("--reuse replays nothing, so --{k} would change nothing")) }
    let mut odd = Default::default();
    if !on("reuse") {
        let cfg = at_runtime::yaml::config(&root.join("config.yaml"))?;
        let (coins, stocks) = settle::strategies(&cfg)?;
        if !on("no-fetch") { odd = settle::feed::refresh(&root, &data, &cfg, &coins, &get("start", "2020-01-01"))? }
        let minute_end = settle::feed::minute_end(&data, &cfg)?;
        if let Some(d) = minute_end.map(|e| settle::feed::age_days(e, now)).filter(|d| *d > 2.0) { eprintln!("⚠️ the 1-minute bars end {d:.1} days ago — strategies that watch the stop on 1-minute bars run only up to there") }
        let store_end = settle::feed::store_end(&data, &cfg, &coins)?;
        if let Some(e) = store_end.filter(|e| settle::feed::age_days(*e, now) > 1.0) { eprintln!("⚠️ the copy of the quote store ends at {} UTC (it grows every day at 00:15 UTC) — strategies that look for signals in it run only up to there", at_runtime::replay::iso_naive(e)) }
        let bot = match a.flags.get("bot") { Some(b) => b.into(), None => settle::run::build(&root, "at-bot")? };
        let (start, eq_start, end, code) = (get("start", "2020-01-01"), get("eq-start", "2015-01-02"), get("end", &settle::today(now)), settle::run::code_hash(&root)?);
        settle::run::all(&settle::run::Job { root: &root, data: &data, raw: &raw, bot: &bot, start: &start, eq_start: &eq_start, end: &end, full: on("full"), fetch: !on("no-fetch"), jobs: None, minute_end, store_end, code: &code }, &coins, &stocks, &cfg)?;
    }
    for l in odd { println!("{l}") }      // at the end, where the results are read
    println!("{}", settle::collect(&root, &data, &raw, &to.join("reports"), now)?);
    Ok(())
}

fn list(s: &str) -> Vec<String> { s.split(',').filter(|x| !x.is_empty()).map(String::from).collect() }
/// The list of problems → the last line.
fn verdict(bad: Vec<String>) -> Res<()> { if bad.is_empty() { println!("verdict: pass"); Ok(()) } else { Err(format!("{}\n    {}", bad.len(), bad.join("\n    "))) } }

/// Takes only webhook addresses and channels from the alert settings file (environment variables already set win).
fn load_env(f: &Path) -> Res<()> {
    let t = std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
    for (k, v) in t.lines().filter_map(|l| l.trim().split_once('=')).filter(|x| ["DISCORD_WEBHOOK_URL", "NOTIFY_CHANNELS"].contains(&x.0)) { if std::env::var_os(k).is_none() { std::env::set_var(k, v.trim().trim_matches(['"', '\''])) } }
    Ok(())
}
/// Reviving comes first, sending the alert last. root = the repository whose backups --check looks at.
fn cmd_watchdog(root: Option<&Path>, env: Option<&Path>, limit: u64, check: bool) -> Res<i32> {
    let home = PathBuf::from(std::env::var("HOME").map_err(|_| "no HOME")?);
    let (dir, now) = (home.join(".cache/auto_trader_watchdog"), &at_ops::now_s as &dyn Fn() -> f64);
    let mail = dir.join("alert_outbox");
    // launchd's PATH has neither of the two programs
    let path = format!("{}:/opt/homebrew/bin:/usr/local/bin", std::env::var("PATH").unwrap_or("/usr/bin:/bin".into()));
    let which = |n: &str| path.split(':').map(|d| format!("{d}/{n}")).find(|p| Path::new(p).exists()).unwrap_or(n.into());
    let dog = watchdog::Dog { docker: which("docker"), orbctl: which("orbctl"), df: which("df"), dir, pause: home.join(".at_orbstack_paused"), now, sleep: &at_ops::nap, tell: &|lv, text| alerts::put(&mail, now(), "watchdog", lv, text) };
    if check {
        println!("{}", dog.look());
        if let Some(r) = root { println!("ledger backup {}", stack::backup_check(&r.join("reports/db_backup"), now(), 50.0).unwrap_or_else(|e| e)) }
        return Ok(0)
    }
    {
        let (log, mail) = (dog.dir.join("watchdog.log"), mail.clone());
        watchdog::end_by(std::time::Duration::from_secs(limit), move || {
            let msg = "the Mac watchdog could not finish in time and ended itself — something hangs (file permissions, disk, Docker)";
            println!("{msg}");
            if let Err(e) = std::fs::File::options().append(true).create(true).open(&log).and_then(|mut f| std::io::Write::write_all(&mut f, format!("{} {msg}\n", at_runtime::replay::iso_naive(((at_ops::now_s() + 9.0 * 3600.0) * 1e6) as i64)).as_bytes())) { println!("{}: {e}", log.display()) }
            if let Err(e) = alerts::put(&mail, at_ops::now_s(), "watchdog", "error", msg) { println!("{e}") }
        });
    }
    let rc = dog.tick();
    load_env(&env.map_or(home.join(".config/auto_trader/watchdog.env"), Path::to_path_buf)).unwrap_or_else(|e| dog.log(&format!("could not read the alert settings — alerts only pile up in the box: {e}")));
    let d = alerts::Discord::from_env();
    let post = |user: &str, lv: &str, text: &str| d.as_ref().map(|d| d.say(user, lv, text)).unwrap_or_default();
    match alerts::flush(&mail, now(), d.is_some().then_some(&post as alerts::Post)) {
        Ok(r) if r.sent + r.left + r.dropped > 0 => dog.log(&format!("alerts: sent {} · left {} · dropped {}", r.sent, r.left, r.dropped)),
        Ok(_) => {}
        Err(e) => dog.log(&e),
    }
    Ok(rc)
}

fn go(cmd: &str, a: &[String]) -> Res<()> {
    if cmd == "settle" { return cmd_settle(a) }
    if cmd == "lock" {      // the command behind it is passed on as it is
        let first = a.first().is_some_and(|x| x == "--first");
        std::process::exit(tools::lock(&tools::lock_file()?, first, &a[first as usize..], tools::calm)?);
    }
    let a = args(a, &["check", "lang"], &["tests", "only", "env", "limit", "base", "secs", "out", "side", "clock"])?;
    let (flag, rest) = (|k: &str| a.flags.get(k).map_or("", String::as_str), &a.rest);
    let few = |n: usize| if rest.len() > n { Err(format!("unknown argument {}", rest[n])) } else { Ok(()) };
    if cmd == "trades" { few(2)?; let [x, y] = &rest[..] else { return Err("two files are needed".into()) }; let n = tools::compare(x.as_ref(), y.as_ref())?; return verdict(if n > 0 { vec![format!("differs {n}")] } else { vec![] }) }
    if cmd == "wait" {
        few(1)?;
        let m = rest.first().map_or(Ok(6.0), |m| m.parse::<f64>()).ok().filter(|m| *m >= 0.0).ok_or("minutes are needed")?;
        if m > 118.0 { return Err("work longer than the time between two 2-hour bars (118 minutes) cannot start without an overlap — split it".into()) }
        stack::Ops::new(PathBuf::new()).wait(m);
        return Ok(());
    }
    if cmd == "watchdog" {      // the way of launchd does not open the repository
        few(0)?;
        let p = |k: &str| a.flags.get(k).map(Path::new);
        let limit = a.flags.get("limit").map_or(Ok(watchdog::LIMIT_S), |s| s.parse()).map_err(|_| "--limit is in seconds")?;
        std::process::exit(cmd_watchdog(p("root"), p("env"), limit, a.flags.contains_key("check"))?);
    }
    let root = at_ops::root(a.flags.get("root"))?;
    let ops = || stack::Ops::new(root.clone());
    match cmd {
        "release" => verdict(ops().release(rest)?),
        "ship" => {
            if std::env::var_os(tools::HELD).is_some() { return Err("ship is not wrapped in lock — its steps take their turns by themselves".into()) }
            at_runtime::live::catch_signals();
            let clock = match flag("clock") { "none" => vec![], "" => list("daily,stocks"), l => list(l) };
            println!("building at-ops of this commit");      // the steps run with the code that is released
            at_ops::run(at_ops::cargo(&root).args(["build", "--release", "--locked", "-p", "at-ops"]))?;
            let me = root.join("rust/target/release/at-ops").to_string_lossy().into_owned();
            verdict(ship::Ship { root: root.clone(), me, npx: "npx".into(), now: &at_ops::now_s, sleep: &at_ops::nap }.go(rest, &clock)?)
        }
        "status" => { few(0)?; verdict(ops().status()?) }
        "logs" => { few(1)?; verdict(ops().logs(rest.first().map_or("15m", String::as_str))?) }
        "ci" => { few(0)?; at_runtime::live::catch_signals(); verdict(ci::go(&root, "gh", &at_ops::nap)?) }
        "closed" => { few(1)?; for l in ops().closed(rest.first().map_or("7d", String::as_str))? { println!("{l}") } verdict(vec![]) }
        "costs" => {
            few(1)?;
            let now = (at_ops::now_s() * 1000.0) as i64;
            for l in ops().costs(rest.first().map_or("since_isolation", String::as_str), &mut |p, c, t| fills::minute(p, c, t, now))? { println!("{l}") }
            verdict(vec![])
        }
        "drill" => { few(0)?; at_runtime::live::catch_signals(); verdict(ops().drill()?) }
        "clock" => { at_runtime::live::catch_signals(); verdict(clock::go(&root, rest)?) }
        "screen" => {
            at_runtime::live::catch_signals();      // cleans up Chrome and the temp profile even when cut off
            let base = a.flags.get("base").map_or("http://127.0.0.1:8000", String::as_str).trim_end_matches('/');
            let secs = a.flags.get("secs").map_or(Ok(15), |s| s.parse::<usize>()).ok().filter(|s| (5..=600).contains(s)).ok_or("--secs is 5~600")?;
            let out = root.join(a.flags.get("out").map_or("results/render", String::as_str));
            let all: Vec<String> = if rest.is_empty() { screen::PAGES.map(String::from).to_vec() } else { rest.to_vec() };
            if a.flags.contains_key("lang") { return verdict(screen::languages(base, &all, &out)?) }
            let mut bad = screen::pages(base, &all, &out, 4.0)?;
            println!("pictures = {}", out.display());
            let on = |p: &str| all.iter().any(|x| x == p);
            if on("/app/chart") { bad.extend(chart::chart(base)?) }
            let (b, unsure) = if on("/app/") { screen::board(base, secs)? } else { (vec![], vec![]) };
            bad.extend(b);
            if bad.is_empty() && !unsure.is_empty() { return Err(format!("unknown (what was looked at is fine) — {}", unsure.join(" · "))) }
            verdict(bad)
        }
        "backup-check" => { few(0)?; println!("{}", stack::backup_check(&root.join("reports/db_backup"), at_ops::now_s(), 26.0)?); verdict(vec![]) }
        "tree" => {
            let at = |d: &String| std::path::absolute(d).map_err(|e| format!("{d}: {e}"));      // git runs at the root of the repository
            match rest.split_first() {
                None => println!("{}", tree::list(&root)?),
                Some((c, r)) if c == "add" && (1..=2).contains(&r.len()) => tree::add(&root, &at(&r[0])?, r.get(1).map(String::as_str))?,
                Some((c, r)) if c == "rm" => tree::rm(&root, r)?,
                _ => return Err("tree · tree add <folder> [commit] · tree rm <folder…>".into()),
            }
            verdict(vec![])
        }
        "hook" => { few(1)?; std::process::exit(hook::go(&root, rest.first().map_or("", String::as_str), &mut std::io::stdin())) }
        "tests" => { few(0)?; let n = match flag("side") { "" => tools::SIDE, x => x.parse().map_err(|_| format!("--side is no number {x}"))? }; verdict(tools::suite(&root, &root.join("results/gate"), n)?) }
        "test" => {
            few(2)?;
            verdict(tools::some(&root, rest.first().ok_or("the name of a crate is needed")?, &list(flag("tests")), rest.get(1).map_or("", String::as_str))?)
        }
        "gate" => { few(0)?; verdict(tools::gate(&root, &std::env::current_exe().map_err(|e| e.to_string())?)?) }
        "mutate" => {
            few(1)?;
            let (f, tests) = (rest.first().ok_or("a list file is needed")?, list(flag("tests")));
            if tests.is_empty() { return Err("the tests to run are needed: --tests".into()) }
            let only = list(flag("only")).iter().map(|x| x.parse().map_err(|_| format!("--only {x}"))).collect::<Res<Vec<usize>>>()?;
            if std::env::var_os(tools::HELD).is_some() { return Err("mutate is not wrapped in lock — it takes its turn for every entry by itself".into()) }
            at_runtime::live::catch_signals();
            verdict(tools::mutate(&root, f.as_ref(), &tests, &only, std::time::Duration::from_secs(260), Some(&tools::lock_file()?))?)
        }
        _ => Err(format!("unknown command {cmd} — run at-ops alone to see how it is used")),
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if std::env::args().next().is_some_and(|p| Path::new(&p).file_name().is_some_and(|n| n == "curl")) {      // called by this name only inside the emulator's containers
        std::process::exit(clock::curl(&a).unwrap_or_else(|e| { eprintln!("{e}"); 1 }))
    }
    let Some(cmd) = a.first() else {
        eprintln!("{}", include_str!("main.rs").lines().take_while(|l| l.starts_with("//!")).map(|l| l.get(4..).unwrap_or("")).collect::<Vec<_>>().join("\n"));
        std::process::exit(2)
    };
    if let Err(e) = go(cmd, &a[1..]) { println!("verdict: fail {e}"); std::process::exit(1) }
}
