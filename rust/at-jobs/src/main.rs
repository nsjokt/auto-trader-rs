//! at-jobs — the scheduled jobs and their runner. Runs in the repository root (container = /app).
//!   at-jobs run        keeps running by the timetable (sched.rs)
//!   at-jobs flush      empty the alert outbox
//!   at-jobs backup     back up ledgers and wallets (reports/db_backup)
//!   at-jobs cleanup    delete old events
//!   at-jobs listing    Upbit listing notices → a private strategy's signal source (not in the public copy)
//!   at-jobs tiers      maintenance margin tiers
//!   at-jobs basis|bithumb|appranks|topn   the four small collectors
//!   at-jobs brief      morning briefing
//!   at-jobs pricealert price alerts set on the chart
//!   at-jobs parity [strategy]   compare the paper ledger with the replay (only engines whose bar has just closed; a named strategy as well)
//!   at-jobs replaydata <strategy> <start date>   fetch that strategy's replay data up to now
//!   at-jobs replaydata kimp-windows XRP:start:end,…   1-minute bars of the premium pair's KRW transfer windows (settlement)
//!   at-jobs ledger coin|pos|sns|us   one cycle of an LLM judgement ledger
//!   at-jobs ledger files   one cycle of every instruction file (strategies/*.llm.md) the config switches on, asked in one call
//!   at-jobs judgewatch are the ledgers written on time (fails if not)
//!   at-jobs discord    take Discord commands (keeps running)
//!   at-jobs liq        record forced liquidations (keeps running)
//!   at-jobs book       record book summaries (keeps running)
//!   at-jobs report daily|weekly|monthly [--send]   make a report file (--send = to the messenger)
use at_jobs::{alerts, backup, book, brief, cleanup, collect, discord, ledger, liq, parity, pricealert, replay_data, report, sched, tiers, web};
use at_runtime::ledger::now_s;
use at_runtime::live::{catch_signals, STOP};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

fn run() -> Result<(), String> {
    let (root, me) = (std::env::current_dir().map_err(|e| e.to_string())?, std::env::current_exe().map_err(|e| e.to_string())?);
    let mut s = sched::Sched::new(sched::JOBS, root, me, alerts::outbox(), now_s())?;
    catch_signals();
    eprintln!("scheduler starts: {} jobs", sched::JOBS.len());
    while !STOP.load(Ordering::SeqCst) {
        s.step(now_s());
        std::thread::sleep(Duration::from_millis(500));
    }
    // Starts nothing new and waits for what runs (within Docker's 10 s before the kill) — killed after an alert was sent and before it was deleted, it would go out twice
    let end = Instant::now() + Duration::from_secs(8);
    while s.running() > 0 && Instant::now() < end { s.reap(now_s()); std::thread::sleep(Duration::from_millis(50)) }
    eprintln!("scheduler ends: {} jobs still running", s.running());
    Ok(())
}

fn flush() -> Result<(), String> {
    let d = alerts::Discord::from_env();
    if d.is_none() { eprintln!("no Discord webhook is set — alerts stay in the box") }
    let post = |user: &str, level: &str, text: &str| d.as_ref().map(|d| d.say(user, level, text)).unwrap_or_default();
    let r = alerts::flush(&alerts::outbox(), now_s(), d.is_some().then_some(&post as alerts::Post))?;
    println!("{{\"sent\": {}, \"left\": {}, \"dropped\": {}, \"busy\": {}}}", r.sent, r.left, r.dropped, r.busy);
    Ok(())
}

fn write_report(period: &str, send: bool) -> Result<(), String> {
    while period == "daily" && report::wait(Path::new("."), now_s())? { std::thread::sleep(Duration::from_secs(2)) }
    let r = report::make(Path::new("."), period, now_s())?;
    std::fs::create_dir_all(r.path.parent().unwrap()).and_then(|_| std::fs::write(&r.path, &r.text)).map_err(|e| format!("{}: {e}", r.path.display()))?;
    println!("saved: {}\n{}", r.path.display(), r.brief);
    let mut bad = r.bad.clone();
    match (send, alerts::Discord::from_env()) {
        (false, _) => {}
        (true, None) => bad.push("asked to send, but no Discord webhook is set".into()),
        (true, Some(d)) => {
            let a = d.file("auto_trader", &r.brief, &r.path);
            if a.ok() { println!("sent") }
            else {      // the outbox holds text only — leave the summary and where the file is, to be sent again
                eprintln!("the attachment was not sent: HTTP {} {}", a.code, a.body);
                alerts::put(&alerts::outbox(), now_s(), "evaluation_report", "info", &format!("{}\n(the attachment was not sent — file: {})", r.brief, r.path.display()))?;
                println!("the summary was left in the alert box");
            }
        }
    }
    if bad.is_empty() { Ok(()) } else { Err(format!("the report is not complete — {}", bad.join(" · "))) }
}

fn env(k: &str, or: &str) -> String { std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| or.into()) }

fn write_brief() -> Result<(), String> {
    let model = env("LLM_MODEL", "");
    let lang = env("LLM_LANG", "English");      // no language pack translates what the model writes
    let ask = |p: &str| brief::claude("claude", &model, &format!("Write the summary in {lang}.\n\n{p}"), Duration::from_secs(120));
    brief::run(Path::new("."), &env("DASHBOARD_BASE", "http://dashboard:8000"), now_s(), &web::get, (!model.is_empty()).then_some(&ask as brief::Ask)).map(|s| println!("{s}"))
}

fn price_alerts() -> Result<(), String> {
    let d = alerts::Discord::from_env();
    let say = |t: &str| d.as_ref().is_some_and(|d| d.say("price_alert", "info", t).ok());
    pricealert::run(Path::new("data/price_alerts.json"), &env("MARKETDATA_BASE", "http://marketdata:8090"), now_s(), &web::get, &say).map(|s| println!("{s}"))
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["run"] => run(),
        ["flush"] => flush(),
        ["backup"] => backup::daily(Path::new("data"), Path::new("reports/db_backup"), now_s()).map(|s| println!("{s}")),
        ["cleanup"] => cleanup::run(Path::new("data/trades.db")).map(|s| println!("{s}")),
        #[cfg(private)]
        ["listing"] => at_jobs::listing::run(Path::new(at_jobs::listing::DIR), (now_s() * 1e6) as i64, &web::get).map(|s| println!("{s}")),
        ["parity"] => parity::main(None, now_s()),
        ["parity", strategy] => parity::main(Some(strategy), now_s()),
        ["replaydata", strategy, start] => replay_data::main(strategy, start, now_s()),
        ["ledger", which] => ledger::main(which, Path::new("data")).and_then(|j| { println!("{}", j.dumps()); j.some("error").map_or(Ok(()), |e| Err(format!("the {which} ledger could not write this round — {}", e.s().unwrap_or("no reason")))) }),
        ["judgewatch"] => {
            let (now, data) = ((now_s() * 1e6) as i64, Path::new("data"));
            let told = ledger::watch::tell_replaced(now, data, Path::new("logs/judge_fallback_told.txt"), &alerts::outbox());
            let late = ledger::watch::run(now, data).map(|s| println!("{s}"));
            let bad: Vec<String> = [late.err(), told.err()].into_iter().flatten().collect();      // one failure does not hide the other
            if bad.is_empty() { Ok(()) } else { Err(bad.join("\n")) }
        }
        ["tiers"] => tiers::run(Path::new("data/maint_tiers.json"), (now_s() * 1e6) as i64, &web::get).map(|s| println!("{s}")),
        ["basis"] => collect::basis(Path::new("data/futures/basis_state.json"), &alerts::outbox(), (now_s() * 1e6) as i64, &web::get).map(|s| println!("{s}")),
        ["bithumb"] => collect::bithumb(Path::new("data/announcements"), (now_s() * 1e6) as i64, &web::get).map(|s| println!("{s}")),
        ["appranks"] => collect::app_ranks(Path::new("data/app_rank"), (now_s() * 1e6) as i64, &web::get).map(|s| println!("{s}")),
        ["topn"] => collect::top_n(Path::new("data/universe"), (now_s() * 1e6) as i64, &web::get).map(|s| println!("{s}")),
        ["brief"] => write_brief(),
        ["pricealert"] => price_alerts(),
        ["discord"] => discord::run(Path::new(".")),
        ["book"] => book::run(Path::new("data/orderbook")),
        ["liq"] => liq::run(Path::new("data/liquidations")),
        ["report", period] => write_report(period, false),
        ["report", period, "--send"] => write_report(period, true),
        _ => Err("usage: at-jobs run|flush|backup|cleanup|listing|parity [strategy]|replaydata <strategy> <start>|ledger coin/pos/sns/us/files|judgewatch|tiers|basis|bithumb|appranks|topn|brief|pricealert|discord|liq|book|report daily|weekly|monthly [--send]".into()),
    };
    if let Err(e) = r { eprintln!("error: {e}"); std::process::exit(1) }
}
