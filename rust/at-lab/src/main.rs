//! at-lab — 전략 후보를 거래소·시장·종목·주기 칸으로 한꺼번에 잰다. 측정만 한다(매매·설정은 그대로, data/ 는 `data --fetch` 만 고친다).
//!   at-lab list
//!   at-lab plugins [--root 저장소]
//!     strategies/ 의 전략 파일마다 한 줄: refused(까닭과 줄 번호) · ready · judged(판정과 날) · changed since the judgement · unknown. 거부된 파일이 있거나 빌드한 뒤 폴더가 바뀌었으면 종료 코드 1.
//!     파일을 넣고 빌드하면 후보가 된다(이름 = 파일 이름). 판정은 results/lab/<이름>/ 에서 읽는다 — judge 에 --out 을 주면 여기 보이지 않는다.
//!   at-lab <후보|운영 전략> --venues binance --markets spot --targets BTC+ETH,SOL --tfs 2h,1d
//!          [--sets 이름,…] [--start 날짜] [--end 날짜] [--no-common] [--min-trades 20] [--workers N] [--data 폴더] [--out 폴더] [--trades 파일] [--root 저장소]
//!   at-lab judge <후보> --venues binance,okx,bybit --markets perp --targets BTC+ETH --tfs 1d [--sets 이름] [--settle 결산 폴더] [--workers N] [--data 폴더] [--out 폴더] [--root 저장소]
//!     승격 판정(한 칸, 첫 거래소 = 운영할 곳). 기간은 늘 자료 전부 — 고를 수 없다. 종료 코드 0 합격 · 2 불합격·모름·주의 · 1 실행 실패. 설정·대기 목록에는 쓰지 않는다.
//!     --targets 는 쉼표 = 칸, + = 한 칸의 종목 묶음 · --no-common = 겹치는 기간으로 자르지 않고 칸마다 자기 자료 전부 · --trades = 거래를 한 줄씩
//!   at-lab data [--fetch] [--venues …] [--markets …] [--targets BTC+ETH,SOL] [--tfs …] [--data 폴더] [--workers N] [--root 저장소]
//!     재기 전에 칸이 읽을 봉·펀딩 파일을 본다: 끝 시각 · 빠진 봉 · 값 결함. 낡았거나 없거나 결함이 있으면 종료 코드 1.
//!     --fetch = 낡은 파일을 거래소에서 이어 받고 다시 본다. 겹치는 봉이 거래소 값과 다르면 말하고 바꾼다
//!     종목을 안 고르면 결함은 모든 파일에서, 낡음·없음은 BTC·ETH·SOL 에서만 센다(상장폐지로 멈춘 파일이 섞여 있다). 운영 전략 재생의 입력(시세 저장소 사본·1분봉)은 at-ops settle 이 본다
//!   at-lab pine-survey <원문 폴더> --bars 봉폴더 --out 표.csv [--gt TV결과.json] [--only 글] [--workers N] [--root 저장소]
//!     Pine 파일을 하나씩 바꿔 빌드하고 돌려 본 표. TV 결과가 있으면 순이익을 견준다(2% 또는 1.0 이내).
//!   at-lab import <파일.pine | https://www.tradingview.com/script/…> [--name 이름] [--long 조건] [--short 조건] [--exit 조건] [--hold 봉수] [--venues … --markets … --targets … --tfs … 그 밖의 행렬 인자] [--settle 결산 폴더]
//!     주소면 그 공개 페이지에 실린 소스를 results/pine/ 에 받아 쓴다. 보호된 스크립트처럼 소스가 안 실린 페이지는 '못 받음'.
//!     Pine 하나를 후보로 옮기고 빌드한 뒤 행렬, 시장·종목 칸·주기가 하나씩이면 이어서 judge 까지. strategy() 는 자기 진입·청산, indicator() 는 조건('RSI<30' · 'Buy' · 'Fast>Slow')으로.
//!   at-lab ledger <coin|us|pos|sns> [--stop] [--rule-a] [--data 폴더] [--root 저장소]
//!     LLM 판단 장부의 판정(M61·M62·M65·M66 등록 문서 그대로, 시계 = 첫 Opus 회차부터). 때가 안 됐으면 며칠·몇 건이 찼는지만 말한다. 때가 되면 시세를 받아 한 번만 판정하고 results/m61·m62·m65·m66/verdict.json 에 남긴다.
//!     --stop = 30일이 찬 뒤의 운영 점검(쏠림·쉼·실패) · --rule-a = 안건 A(coin 만, M61 이 판정에 이른 뒤에만) → results/m61/rule_a.json. 종료 코드 0 통과·계속 · 2 불통과·중단·아직 · 1 실행 실패
//!   at-lab llm data [--data 폴더] [--root 저장소]
//!   at-lab llm check [--bundle 이름] [--data 폴더] [--root 저장소]
//!     새 지표 묶음(config/llm_trials.yaml)의 등록을 본다: 겹친 칸·설명 어긋남을 거절하고, 모델이 볼 값과 단순 규칙의 지난 2년 성과(참고)를 보인다. 모델은 부르지 않는다.
//!   at-lab llm ask --variant <이름|all> --cycle 2026-11-20T08:02:00+00:00 [--dry] · at-lab llm guess --n 2 [--dry]
//!   at-lab llm score [--confirm]
//!     LLM 매매 연구(M105, docs/2026-12-28-m105-llm-rnd-design.md). data = 과거 원자료를 results/lab/llm/raw/ 에 받고 등록된 물음 글을 모두 만들어 본다. ask = 회차 하나를 변형마다 한 번씩 묻는다, guess = 가린 자료로 종목과 달을 맞혀 보게 한다.
//!     부름은 config/llm_variants.yaml 의 calls_total 까지(지금까지 모두 합친 수, 실패도 셈, 어느 작업 폴더에서든 본 폴더의 results/lab/llm/ask/calls.jsonl 에서 센다). 이미 답이 있으면 건너뛰고, 장부 회차 앞뒤는 쉬고, 다른 모델이 답하거나 실패하면 멈춘다. --dry = 부르지 않고 몇 번·몇 글자인지만.
//!     score = 등록된 판정. 답이 다 차기 전에는 '아직' 이라고만 한다. --confirm = 확인 구간(고르는 구간을 통과한 변형이 있을 때, 한 번만).
//! 결과 = results/lab/<이름>/<날짜>/{cells.csv,summary.md}. 마지막 줄 = 판정, 실패한 칸이 있거나 돈 칸이 없으면 종료 코드 1.
use at_engines::spec::days;
use at_lab::fetch;
use at_lab::{candidates, matrix, Res};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

fn go() -> Res<(String, i32)> {
    let usage = "usage: at-lab list | at-lab plugins | at-lab [judge] <name> --venues … --markets … --targets … --tfs …";
    let mut it = std::env::args().skip(1);
    let mut name = it.next().ok_or(usage)?;
    let judge = name == "judge";
    if judge { name = it.next().ok_or(usage)? }
    if name == "pine-survey" {
        let (from, mut f) = (PathBuf::from(it.next().ok_or(usage)?), HashMap::new());
        while let Some(x) = it.next() { if !["--bars", "--out", "--gt", "--only", "--workers", "--root"].contains(&x.as_str()) { return Err(format!("unknown argument {x}")) } let v = it.next().ok_or_else(|| format!("{x} has no value"))?; f.insert(x, v); }
        let need = |k: &str| f.get(k).map(PathBuf::from).ok_or_else(|| format!("{k} is needed"));
        let out = need("--out")?;
        let a = at_lab::survey::Ask { from, bars: need("--bars")?, gt: f.get("--gt").map(PathBuf::from), work: std::env::temp_dir().join(format!("pine-survey-{}", std::process::id())), root: at_ops::root(f.get("--root"))?, workers: f.get("--workers").map_or(Ok(4), |v| v.parse().map_err(|_| format!("--workers: not a number ({v})")))?, only: f.get("--only").cloned().unwrap_or_default(), out };
        return Ok((at_lab::survey::go(&a)?, 0));
    }
    if name == "ledger" {
        let (mut a, mut data) = (at_lab::ledger::Ask { which: it.next().ok_or("usage: at-lab ledger coin|us|pos|sns [--stop] [--rule-a]")?, stop: false, rule_a: false, data: PathBuf::new(), root: PathBuf::new(), now: (at_ops::now_s() * 1000.0) as i64,
            get: &|u| { std::thread::sleep(std::time::Duration::from_millis(300)); at_jobs::ledger::collect::http_get(u) } }, None);      // 1분봉 90일 = 요청 수백 번 — 운영 봇과 같은 주소의 호출 한도를 나눠 쓴다
        let mut root = None;
        while let Some(x) = it.next() {
            match x.as_str() { "--stop" => a.stop = true, "--rule-a" => a.rule_a = true, "--data" => data = Some(it.next().ok_or("--data has no value")?), "--root" => root = Some(it.next().ok_or("--root has no value")?), _ => return Err(format!("ledger does not take {x}")) }
        }
        a.root = at_ops::root(root.as_ref())?;
        if root.is_none() { a.root = at_lab::llm::main_tree(&a.root)? }      // 판정은 한 번만 — 다른 작업 폴더에서 다시 재지 못하게 본 폴더의 결과를 본다
        a.data = data.map_or(a.root.join("data"), PathBuf::from);
        return at_lab::ledger::run(&a);
    }
    if name == "llm" { return at_lab::llm::run(it) }
    if name == "import" {
        let from = it.next().ok_or(usage)?;
        let page = from.starts_with("http").then(|| fetch::slug(&from)).transpose()?;
        let (mut a, mut rest) = (at_lab::pine::import::Ask { from: PathBuf::from(page.as_ref().map_or(from.as_str(), |s| s.split_once('-').map_or(s, |x| x.1))), root: at_ops::root(None)?, ..Default::default() }, vec![]);
        a.name = at_lab::pine::import::name(&a.from);
        while let Some(x) = it.next() {
            if x == "--no-common" { rest.push((x, String::new())); continue }
            let v = it.next().ok_or_else(|| format!("{x} has no value"))?;
            match x.as_str() { "--name" => a.name = at_lab::pine::import::name(&PathBuf::from(v)), "--long" => a.long = v, "--short" => a.short = v, "--exit" => a.exit = v, "--hold" => a.hold = v.parse().map_err(|_| format!("--hold {v}"))?, "--root" => a.root = at_ops::root(Some(&v))?, _ => rest.push((x, v)) }
        }
        if let Some(s) = &page { a.from = fetch::save(&a.root, s, &at_jobs::web::get)?; println!("fetched → {}", a.from.display()) }
        at_lab::pine::import::go(&a)?;
        println!("candidate {} registered and built → rust/at-lab/src/{{candidates,pine}}/{}.rs", a.name, a.name);
        if rest.is_empty() { return Ok((format!("next: at-lab {} --venues … --markets … --targets … --tfs …", a.name), 0)) }
        // 방금 빌드한 새 실행 파일로 — 지금 도는 것에는 이 후보가 없다
        let run = |judge: bool| -> Res<i32> {
            let mut c = std::process::Command::new(a.root.join("rust/target/release/at-lab"));
            if judge { c.arg("judge"); }
            c.arg(&a.name).args(["--root"]).arg(&a.root);
            for (k, v) in rest.iter().filter(|r| if judge { ["--venues", "--markets", "--targets", "--tfs", "--workers", "--data", "--settle"].contains(&r.0.as_str()) } else { r.0 != "--settle" }) { c.arg(k); if !v.is_empty() { c.arg(v); } }
            c.status().map_err(|e| format!("at-lab: {e}"))?.code().ok_or_else(|| "at-lab was ended by a signal".into())
        };
        let code = run(false)?;
        if code != 0 { return Err(format!("the matrix ended with {code}")) }
        let one = ["--markets", "--targets", "--tfs"].iter().all(|k| rest.iter().any(|r| r.0 == *k && !r.1.contains(',')));
        return if one { Ok((String::new(), run(true)?)) } else { Ok(("no verdict for more than one cell — one at a time with at-lab judge".into(), 0)) };
    }
    if name == "list" {
        for c in candidates::all() { println!("{:<22} {} · parameter sets {}", c.id, c.what, c.sets.len()) }
        println!("operating strategies: {}", at_engines::registry::strategies().iter().map(|s| s.decl.id).collect::<Vec<_>>().join(" "));
        return Ok((String::new(), 0));
    }
    if name == "plugins" {
        let root = match (it.next().as_deref(), it.next(), it.next()) { (None, ..) => None, (Some("--root"), Some(r), None) => Some(r), _ => return Err("usage: at-lab plugins [--root repository]".into()) };
        let (t, ok) = at_lab::plugins::table(at_engines::plugins::BUILT, &at_ops::root(root.as_ref())?)?;
        return Ok((t, i32::from(!ok)));
    }
    let (mut f, mut common, mut fetch_data) = (HashMap::new(), true, false);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--no-common" | "--start" | "--end" | "--min-trades" | "--trades" if judge => return Err(format!("a verdict does not take {x} — with a chosen span or bar it would be no verdict")),
            "--settle" if !judge => return Err("--settle only goes with judge".into()),
            "--no-common" => common = false,
            "--fetch" => fetch_data = true,
            "--venues" | "--markets" | "--targets" | "--tfs" | "--sets" | "--start" | "--end" | "--min-trades" | "--workers" | "--data" | "--out" | "--settle" | "--trades" | "--root" => { let v = it.next().ok_or_else(|| format!("{x} has no value"))?; f.insert(x, v); }
            _ => return Err(format!("unknown argument {x}\n{usage}")),
        }
    }
    let list = |k: &str| -> Vec<String> { f.get(k).map_or(vec![], |v: &String| v.split(',').map(|x| x.trim().to_string()).collect()) };
    let need = |k: &str| Some(list(k)).filter(|l| !l.is_empty() && l.iter().all(|x| !x.is_empty())).ok_or_else(|| format!("{k} is needed\n{usage}"));
    let num = |k: &str, d: usize| f.get(k).map_or(Ok(d), |v| v.parse::<usize>().map_err(|_| format!("{k}: not a number ({v})")));
    let date = |k: &str| f.get(k).map(|v| days(v).map(|d| d as f64 * 86400.0)).transpose();
    let (root, now, t0) = (at_ops::root(f.get("--root"))?, at_ops::now_s(), Instant::now());
    let cores = std::thread::available_parallelism().map_err(|e| e.to_string())?.get();
    if fetch_data && name != "data" { return Err("--fetch only goes with data".into()) }
    if name == "data" {
        if let Some(k) = f.keys().map(String::as_str).chain((!common).then_some("--no-common")).find(|k| !["--venues", "--markets", "--targets", "--tfs", "--data", "--workers", "--root"].contains(k)) { return Err(format!("data does not take {k}")) }
        let coins: Vec<String> = list("--targets").iter().flat_map(|t| t.split('+')).map(|x| x.trim().to_uppercase()).collect();
        let (data, bases) = (f.get("--data").map_or(root.join("data"), PathBuf::from), [&list("--venues")[..], &list("--markets"), &coins, &list("--tfs")]);
        let look = || at_lab::data::check(&data, bases, num("--workers", cores)?, now);
        let mut l = look()?;
        if fetch_data {
            let bad = at_lab::data::fetch(&data, &l, &at_jobs::web::get, std::time::Duration::from_millis(250), now);
            if !bad.is_empty() { return Err(format!("files missing {} — {}", bad.len(), bad.join(" · "))) }
            l = look()?;
        }
        let bad = l.iter().filter(|i| i.fails()).count();
        let line = format!("of {} data files, stale, none or defect: {bad}", l.len());
        println!("{}", at_lab::data::table(&l));
        return if bad > 0 { Err(line) } else { Ok((line, 0)) };
    }
    let a = matrix::Ask { data: f.get("--data").map_or(root.join("data"), PathBuf::from), venues: need("--venues")?, markets: need("--markets")?, targets: need("--targets")?.iter().map(|x| x.to_uppercase()).collect(), tfs: need("--tfs")?, sets: list("--sets"),
        start: date("--start")?, end: date("--end")?, common, min_trades: num("--min-trades", 20)?, workers: num("--workers", cores)?, now, root, name };
    let out = f.get("--out").map_or(a.root.join("results/lab").join(&a.name).join(at_ops::settle::today(now)), PathBuf::from);
    if judge {
        let (v, line) = at_lab::judge::run(&a, &f.get("--settle").map_or(a.root.join("results/settlement"), PathBuf::from), &out)?;
        return Ok((line, if v == "pass" { 0 } else { 2 }));
    }
    let rows = matrix::run(&a)?;
    matrix::save(&out, &a, &rows)?;
    if let Some(p) = f.get("--trades") { at_ops::replace(&PathBuf::from(p), &matrix::trades_csv(&rows))? }
    for r in rows.iter().filter(|r| r.pass).take(10) { println!("pass {} {}", r.at.join("/"), r.set) }
    for r in rows.iter().filter(|r| r.state == matrix::State::Failed).take(10) { println!("failed {} {}: {}", r.at.join("/"), r.set, r.why) }
    let line = format!("{} · {:.1} s → {}", matrix::counts(&rows), t0.elapsed().as_secs_f64(), out.display());
    if rows.iter().any(|r| r.state == matrix::State::Failed) || !rows.iter().any(|r| r.state == matrix::State::Ran) { return Err(line) }
    Ok((line, 0))
}

fn main() {
    match go() { Ok((l, code)) => { if !l.is_empty() { println!("{l}") } std::process::exit(code) }, Err(e) => { println!("failed: {e}"); std::process::exit(1) } }
}
