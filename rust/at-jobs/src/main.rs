//! at-jobs — 예약 작업과 그 실행기. 저장소 루트(컨테이너 = /app)에서 돈다.
//!   at-jobs run        시각표(sched.rs)대로 계속 돈다
//!   at-jobs flush      알림 보관함 비우기
//!   at-jobs backup     원장·지갑 백업(reports/db_backup)
//!   at-jobs cleanup    오래된 사건 지우기
//!   at-jobs listing    Upbit listing notices → a private strategy's signal source (not in the public copy)
//!   at-jobs tiers      유지증거금 단계표
//!   at-jobs basis|bithumb|appranks|topn   작은 수집 넷
//!   at-jobs brief      아침 브리핑
//!   at-jobs pricealert 차트에서 건 가격 알림
//!   at-jobs parity [전략]   모의매매 원장과 재생을 견준다(봉이 새로 닫힌 엔진만, 전략을 적으면 그것도)
//!   at-jobs replaydata <전략> <시작 날짜>   그 전략의 재생 자료를 지금까지 받기
//!   at-jobs replaydata kimp-windows XRP:start:end,…   1-minute bars of the premium pair's KRW transfer windows (settlement)
//!   at-jobs ledger coin|pos|sns|us   LLM 판단 장부 한 주기
//!   at-jobs judgewatch 장부가 제때 적히나(안 적히면 실패)
//!   at-jobs discord    디스코드 명령 받기(계속 돈다)
//!   at-jobs liq        강제 청산 기록(계속 돈다)
//!   at-jobs book       호가 요약 기록(계속 돈다)
//!   at-jobs report daily|weekly|monthly [--send]   보고 파일을 만들고(--send = 메신저로)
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
    // 새로 띄우지 않고 도는 것을 기다린다(도커의 종료 유예 10초 안) — 알림을 보내고 아직 안 지운 때 죽으면 두 번 간다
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
            else {      // 보관함은 글만 담는다 — 요약과 파일 자리를 남겨 다시 보낸다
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
            let bad: Vec<String> = [late.err(), told.err()].into_iter().flatten().collect();      // 하나가 실패해도 다른 하나를 가리지 않는다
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
        _ => Err("usage: at-jobs run|flush|backup|cleanup|listing|parity [strategy]|replaydata <strategy> <start>|ledger coin/pos/sns/us|judgewatch|tiers|basis|bithumb|appranks|topn|brief|pricealert|discord|liq|book|report daily|weekly|monthly [--send]".into()),
    };
    if let Err(e) = r { eprintln!("error: {e}"); std::process::exit(1) }
}
