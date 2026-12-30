//! at-bot — 실행 파일(M89). 실거래소 주문 경로는 없다(paper 만).
//!   at-bot replay --spec 명세.json --data 데이터루트 --start 초 --end 초 --out 거래.jsonl [--state 폴더]
//!     --state = 폴더의 trades.db·paper_state.db 에서 이어받고 거기에 쓴다(Python 리플레이 작업 폴더의 data/ 와 같은 파일)
//!     주식 전략 = 늘 새 지갑으로, --out = 지갑 파일(JSON). 명세에 pay_dividends 가 있어야 한다
//! 출력 = 원장 거래 행(JSON 한 줄씩, 청산·진입·엔진·종목 순) + 마지막 줄 미청산 — scripts/m89/golden 과 같은 모양.
//!   at-bot run --specs a.spec.json,b.spec.json …   (엔진 여럿 — 나머지 인자는 아래와 같음, --status 없음)
//!   at-bot run --spec 명세.json --state 폴더 --owner 소유자 --store 시세저장소 --md http://marketdata:8090 [--status 파일]   (paper 상시 실행)
//!     --direct true = 시세 서비스가 끊기면 거래소에서 직접(curl) · --cover 45 = 둘째 프로그램: 본 프로그램의 자리가 45초 비면 청산만 대신, 돌아오면 돌려준다(--owner 를 다르게)
//!   at-bot desk --specs a.spec.json,… --state 폴더 --logs 폴더 --owner desk --md http://marketdata:8090 --duties tell,account,alive [--config config.yaml]   (알림·계좌 감시·생존 줄, at_runtime::desk. config = 뜰 때와 날마다 00:30 UTC 에 엔진 명세도 만든다)
//!   at-bot spec --config config.yaml --data 데이터루트 --out 폴더 [--specs-only true]   (운영: 켜진 엔진마다 <엔진>.spec.json + 첫 지갑·꺼진 엔진 거두기·정지 표·배치 목록. true = 명세 파일만 — 지금 것과 견줄 때)
//!   at-bot spec --config config.yaml --data 데이터루트 --strategy <id> --start 초 --end 초 --out 명세.json   (재생 명세 — 엔진이 여럿이면 배열)
use at_engines::{build_live, build_replay, go_live, Daily};
use at_runtime::desk::{self, Desk};
use at_runtime::ledger::Ledger;
use at_runtime::live;
use at_runtime::limits::Limits;
use at_runtime::quotes::Quotes;
use at_runtime::replay::{iso_naive, mask_ids, Driver, UNSAVED};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

fn args() -> Result<(String, HashMap<String, String>), String> {
    let mut it = std::env::args().skip(1);
    let mode = it.next().ok_or("no mode (replay)")?;
    let mut m = HashMap::new();
    while let Some(k) = it.next() {
        let k = k.strip_prefix("--").ok_or_else(|| format!("unknown argument {k}"))?.to_string();
        m.insert(k.clone(), it.next().ok_or_else(|| format!("--{k} has no value"))?);
    }
    Ok((mode, m))
}

fn read_json(p: &str) -> Result<Value, String> { serde_json::from_str(&std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?).map_err(|e| format!("{p}: {e}")) }
fn str_of(v: &Value, k: &str) -> Result<String, String> { v[k].as_str().map(String::from).ok_or_else(|| format!("spec has no {k}")) }

fn replay(a: &HashMap<String, String>) -> Result<(), String> {
    let get = |k: &str| a.get(k).cloned().ok_or_else(|| format!("--{k} is needed"));
    let num = |k: &str| -> Result<f64, String> { get(k)?.parse().map_err(|_| format!("--{k} is epoch seconds")) };
    let specs = match read_json(&get("spec")?)? { Value::Array(v) => v, one => vec![one] };
    if is_equity(&specs[0]) { return replay_equity(a, &specs[0], num("start")?, num("end")?) }
    let (mut engines, mut cx) = build_replay(&specs, &PathBuf::from(get("data")?))?;
    if let Some(d) = a.get("state") {
        cx.ledger = Some((ledger(d)?, str_of(&specs[0], "wallet_key")?));
        for (e, v) in engines.iter_mut().zip(&specs) {
            let mine = cx.restore(&str_of(v, "name")?, &str_of(v, "since")?)?;
            e.resume(cx.ledger()?)?;
            e.restore(&mine)?;
        }
    }
    let delay = specs[0]["close_delay"].as_f64().ok_or("spec has no close_delay")?;
    Driver::new(delay).run(&mut engines, &mut cx, num("start")?, num("end")?)?;
    let mut rows = std::mem::take(&mut cx.trades);
    rows.iter_mut().for_each(mask_ids);
    rows.sort_by_key(|r| ["closed_at", "opened_at", "engine", "symbol"].map(|k| r[k].as_str().unwrap_or("").to_string()));
    let open: Vec<Value> = engines.iter().flat_map(|e| e.open_rows()).collect();
    let mut by: serde_json::Map<String, Value> = Default::default();
    for r in &open { let n = by.entry(r["engine"].as_str().unwrap_or("").to_string()).or_insert(json!(0)); *n = json!(n.as_u64().unwrap_or(0) + 1); }
    let mut open = open;
    open.sort_by_key(|r| ["opened_at", "engine", "symbol"].map(|k| r[k].as_str().unwrap_or("").to_string()));
    let mut out: String = rows.iter().map(|r| format!("{r}\n")).collect();
    let mut last = json!({"open": by, "open_rows": open});
    if !cx.funding_gaps.borrow().is_empty() { last["funding_gaps"] = json!(*cx.funding_gaps.borrow()) }
    out.push_str(&format!("{last}\n"));
    std::fs::write(get("out")?, out).map_err(|e| e.to_string())
}

/// Once-a-day engine (US stocks): how to open it, from the registration table.
type OpenDaily = fn(&Value, &Path, Option<PathBuf>, bool) -> Result<Box<dyn Daily>, String>;
fn daily(v: &Value) -> Option<OpenDaily> { v["strategy"].as_str().and_then(at_engines::registry::find).and_then(|s| s.daily) }
fn is_equity(v: &Value) -> bool { daily(v).is_some() }

/// 주식 재생: 첫날 하루로 시작점을 찍고 끝까지. 하루 계산이라 이어 돌리기 없이 늘 처음부터.
fn replay_equity(a: &HashMap<String, String>, v: &Value, start: f64, end: f64) -> Result<(), String> {
    let get = |k: &str| a.get(k).cloned().ok_or_else(|| format!("--{k} is needed"));
    if a.contains_key("state") { return Err("a stock replay always starts from the beginning, without --state".into()) }
    if !v["pay_dividends"].is_boolean() { return Err("spec has no pay_dividends — false when measuring with dividend-adjusted prices (already in the values), true when comparing with paper trading".into()) }
    let (out, day) = (PathBuf::from(get("out")?), |s: f64| iso_naive((s * 1e6) as i64)[..10].to_string());
    match std::fs::remove_file(&out) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", out.display())), _ => {} }
    let open = daily(v).ok_or("not a once-a-day (stock) strategy")?;
    let mut e = open(v, &PathBuf::from(get("data")?), Some(out), true)?;
    e.advance(&day(start))?;
    e.advance(&day(end))?;
    e.save()
}

fn ledger(dir: &str) -> Result<Ledger, String> { let d = PathBuf::from(dir); Ledger::open(&d.join("trades.db"), &d.join("paper_state.db")) }

/// 상시 실행(live.rs). --specs a,b,… = 엔진마다 스레드 하나(하나가 죽으면 그 엔진만 1초 뒤 명세부터 다시), 상태 파일 = 명세 옆 <엔진>.status.json. --spec = 하나만.
/// 엔진 하나: 가상 시계 = --sim-start·--sim-end(시세 = --data 과거 자료, 시험용), 아니면 --store·--md 로 라이브(paper).
fn run(a: &HashMap<String, String>) -> Result<(), String> {
    live::catch_signals();
    let shared: OnceLock<Arc<Mutex<Limits>>> = OnceLock::new();
    let Some(list) = a.get("specs") else { return run_one(a, &shared, &Default::default()) };
    std::thread::scope(|sc| {
        for spec in list.split(',').filter(|x| !x.is_empty()) {
            let (mut a, shared) = (a.clone(), &shared);
            a.insert("status".into(), spec.replace(".spec.json", ".status.json"));
            a.insert("spec".into(), spec.into());
            sc.spawn(move || {
                let (mut last, back) = (String::new(), Arc::new(AtomicU64::new(0)));
                while !live::STOP.load(Ordering::SeqCst) {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_one(&a, shared, &back))).unwrap_or_else(|_| Err("panic".into()));
                    if r.as_ref().is_err_and(|e| e == NO_COVER) { return }
                    let Err(e) = r else { if a.contains_key("cover") { continue } return };      // 종료 신호 = 정상 · 둘째 프로그램은 자리를 돌려준 것이라 다시 기다린다
                    let wait = if e.contains(UNSAVED) || e.contains(live::HANDOVER) { 90 } else { 1 };   // 저장이 안 되는 원장으로 되풀이하지 않는다. 그동안은 둘째 프로그램이 대신 감시(상태 "저장 실패" → 몇 초 안)
                    if e != last { eprintln!("error: {spec}: {e} — restarting this engine only"); last = e }
                    for _ in 0..wait { if !live::STOP.load(Ordering::SeqCst) { std::thread::sleep(std::time::Duration::from_secs(1)) } }
                }
            });
        }
    });
    Ok(())
}

/// A stock strategy decides once a day, so there is no stop to cover — the second program skips its spec.
const NO_COVER: &str = "engine with nothing to cover";

/// 먼저 뜬 엔진의 한도를 모두가 같이 쓴다.
fn share(mine: &mut Arc<Mutex<Limits>>, all: &OnceLock<Arc<Mutex<Limits>>>) { *mine = all.get_or_init(|| mine.clone()).clone() }

/// 주식 엔진: 봇이 일봉을 다 받고 "이 날까지"(<엔진>.ready.json)를 적으면 그 날까지 진행해 지갑 파일에 저장한다. 하루 한 번이라 그때만 자리(리스)를 쥔다 — 두 프로세스가 같은 날을 두 번 진행하지 않게.
fn run_equity(a: &HashMap<String, String>, text: &str, v: &Value) -> Result<(), String> {
    let get = |k: &str| a.get(k).cloned().ok_or_else(|| format!("--{k} is needed"));
    let open = daily(v).ok_or("not a once-a-day (stock) strategy")?;
    let (spec, dir, owner, name) = (PathBuf::from(get("spec")?), PathBuf::from(get("state")?), get("owner")?, str_of(v, "name")?);
    let (ready, status) = (PathBuf::from(spec.to_string_lossy().replace(".spec.json", ".ready.json")), a.get("status").map(PathBuf::from));
    let (mine, l) = (v["runtime"] == "rust", ledger(&get("state")?)?);
    // 앞 상태 파일의 판단 시각만 잇는다 — 없거나 깨졌으면 '모름'(다음 판단 때 새로 적힌다)
    let mut judged = a.get("status").and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| v["judged_at"].as_f64());
    let (mut fault, mut said, mut retry, mut late) = (None::<String>, 0.0, 0.0, (String::new(), 10.0));      // late = (기다리는 날, 다음 간격 초)
    let mut blind = None::<String>;      // 신호 파일을 못 읽는 동안의 까닭 — 읽히면 저절로 풀린다
    let (mut done, mut brief, mut signal) = (String::new(), Value::Null, String::new());      // brief 가 비어 있음 = 지갑을 아직 못 읽음
    while !live::STOP.load(Ordering::SeqCst) {
        if std::fs::read_to_string(&spec).map_err(|e| format!("spec {}: {e}", spec.display()))? != text { return Err("spec changed — starting again".into()) }
        let now = at_runtime::ledger::now_s();
        if brief.is_null() && now - said >= 10.0 {      // 못 읽는 지갑을 다음 장 마감까지 '운영·$0' 으로 적지 않는다. 고쳐지면 저절로 풀린다
            match open(v, &dir, None, false) {
                Ok(e) => (done, fault, brief) = (e.last_done().unwrap_or("").to_string(), None, e.brief()),
                Err(e) => { if fault.as_ref() != Some(&e) { eprintln!("error: {name}: {e}") } fault = Some(e) }
            }
        }
        let (sig, until) = match ready_until(&ready) { Ok(x) => { blind = None; x } Err(e) => { if blind.as_ref() != Some(&e) { eprintln!("error: {name}: {e}") } blind = Some(e); (signal.clone(), String::new()) } };
        if sig != signal { (signal, retry, late.1) = (sig.clone(), 0.0, 10.0) }      // 봇이 일봉을 새로 받았다 — 늘어난 간격을 버리고 바로(봇은 90초만 기다린다)
        let got = if mine && until > done && now >= retry { l.lease_acquire(&name, &owner, now, 600.0) } else { Ok(false) };          // 만료를 넉넉히: 여기서 도는 일은 1초도 안 걸린다
        if let Err(e) = &got { fault = Some(format!("could not take the seat: {e}")); retry = now + 10.0; said = 0.0 }
        if got == Ok(true) {
            let r = open(v, &dir, None, false).and_then(|mut e| { let n = e.advance(&until)?; Ok((e, n)) });
            if let Err(e) = l.lease_release(&name, &owner) { eprintln!("{name}: releasing the seat failed (it will expire): {e}") }
            match r {
                Ok((e, n)) => {
                    for m in e.notes() { if let Err(x) = desk::alert(&dir, now, "error", m) { eprintln!("error: {x}") } }
                    let (end, b) = (e.last_done().unwrap_or("").to_string(), e.brief());      // 자리를 내놓은 뒤에 — 일봉을 다시 읽는 동안 쥐고 있으면 이어받는 쪽이 그날을 놓친다
                    if n > 0 { judged = Some(now); eprintln!("{name}: {n} days forward → {end}, total {}", b["value"]) }
                    if end < until {                                                  // 밤·주말을 넘길 수 있다 → 로그는 날마다 한 번, 간격은 10초에서 5분까지 늘린다
                        if late.0 != until { eprintln!("{name}: no daily bar up to {until} (record ends {end}) — looking again"); late = (until.clone(), 10.0) }
                        retry = now + late.1;
                        late.1 = f64::min(late.1 * 2.0, 300.0);
                    }
                    (done, fault, brief) = (end, None, b);
                }
                Err(e) => { if fault.as_ref() != Some(&e) { eprintln!("error: {name}: {e}") } fault = Some(e); retry = now + 10.0 }
            }
            said = 0.0;
        }
        if let Some(p) = status.as_ref().filter(|_| now - said >= 10.0) {
            said = now;
            let s = json!({"engine": name, "owner": owner, "state": if mine { "running" } else { "resting" }, "now": now, "fault": fault.as_ref().or(blind.as_ref()), "entry_block": at_engines::drained(v).then_some(live::CLOSED), "engine_capital": brief["value"], "open": brief["holdings"].as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default(),
                           "margin": null, "end": done, "until": until, "equity": true,
                           "why": if mine { brief["why"].clone() } else { Value::Null }, "judged_at": if mine { judged } else { None }});      // 쉬는 엔진은 옛 판단을 새 시각으로 다시 내보내지 않는다
            let tmp = p.with_extension("tmp");
            if let Err(e) = std::fs::write(&tmp, format!("{s}\n")).and_then(|_| std::fs::rename(&tmp, p)) { eprintln!("state file: {e}") }
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Ok(())
}

/// 봇이 적은 '이 날까지'(원문, 날짜). 파일이 없으면 아직 신호가 없는 것(빈 글자), 못 읽거나 날짜가 없으면 오류 — 조용히 '할 일 없음'이 되면 그날을 거른다.
fn ready_until(p: &Path) -> Result<(String, String), String> {
    let sig = match std::fs::read_to_string(p) { Ok(s) => s, Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()), Err(e) => return Err(format!("{}: {e}", p.display())) };
    let v: Value = serde_json::from_str(&sig).map_err(|e| format!("{}: {e}", p.display()))?;
    let until = v["until"].as_str().filter(|d| at_engines::spec::days(d).is_ok()).ok_or_else(|| format!("{}: until is not a date ({})", p.display(), v["until"]))?.to_string();
    Ok((sig, until))
}

/// 엔진 하나를 끝날 때까지. shared = 같은 프로세스 엔진들이 나누는 계좌 한도.
fn run_one(a: &HashMap<String, String>, shared: &OnceLock<Arc<Mutex<Limits>>>, back: &Arc<AtomicU64>) -> Result<(), String> {
    let get = |k: &str| a.get(k).cloned().ok_or_else(|| format!("--{k} is needed"));
    let num = |k: &str, d: f64| -> Result<f64, String> { a.get(k).map_or(Ok(d), |x| x.parse().map_err(|_| format!("--{k} is a number"))) };
    let text = std::fs::read_to_string(get("spec")?).map_err(|e| format!("spec {}: {e}", a["spec"]))?;
    let spec: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if is_equity(&spec) {
        if a.contains_key("cover") { return Err(NO_COVER.into()) }
        return run_equity(a, &text, &spec);
    }
    let str = |k: &str| spec[k].as_str().map(String::from).ok_or_else(|| format!("spec has no {k}"));
    let (dir, sim) = (get("state")?, a.contains_key("sim-start"));
    let own = spec["state_dir"].as_str();                                    // 수동 모의 주문: 원장·지갑 파일이 따로(전략 자본·한도·성적과 안 섞인다)
    let dir = own.map_or(dir.clone(), |d| PathBuf::from(&dir).join(d).to_string_lossy().into_owned());
    let db = PathBuf::from(&dir).join("trades.db");
    let (mut eng, mut cx) = if sim {
        let (mut es, mut c) = build_replay(std::slice::from_ref(&spec), &PathBuf::from(get("data")?))?;
        go_live(&spec, &mut c, &db, None, None)?;
        (es.remove(0), c)
    } else { build_live(&spec, &PathBuf::from(get("store")?), &get("md")?, &db)? };
    if let Some(l) = cx.live.as_mut().filter(|_| a.get("direct").is_some_and(|x| x == "true")) { l.quotes = l.quotes.take().map(|q| q.with_direct(at_runtime::direct::curl)) }
    if let (Some(l), None) = (&mut cx.live, own) { share(&mut l.limits, shared) }
    cx.ledger = Some((ledger(&dir)?, str("wallet_key")?));
    let start = num("sim-start", 0.0)?;
    let cfg = live::Cfg { owner: get("owner")?, close_delay: spec["close_delay"].as_f64().ok_or("spec has no close_delay")?, tick_s: num("tick", 5.0)?, hb_s: num("hb", 10.0)?,
                          ttl_s: num("ttl", 30.0)?, poll_s: num("poll", 0.1)?, mine: spec["runtime"].as_str().is_none_or(|r| r == "rust"), px_fail_s: if own.is_some() { f64::INFINITY } else { num("px-fail", 60.0)? }, hold: spec["hold"].as_str().map(String::from), window: (spec["window"][0].as_f64(), spec["window"][1].as_f64()), spec: Some((PathBuf::from(get("spec")?), text)), fire_on_start: !sim, status: a.get("status").map(PathBuf::from),
                          end: if sim { Some(num("sim-end", 0.0)?) } else { None },
                          cover: if a.contains_key("cover") { Some(live::Cover { after_s: num("cover", 45.0)?, back: back.clone() }) } else { None } };
    let (name, since) = (str("name")?, str("since")?);
    live::run(eng.as_mut(), &mut cx, if sim { live::Time::Sim(start) } else { live::Time::Wall }, &cfg, &live::STOP, |e, c| {
        let mine = c.restore(&name, &since)?;
        eprintln!("{name}: lease taken, {} restored", mine.len());
        e.resume(c.ledger()?)?;
        e.restore(&mine)
    })
}

/// 엔진 명세를 만들 다음 때: 잘 됐으면 다음 00:30 UTC(새로 상장된 코인·바뀐 주문 규칙. 봉이 닫히는 정각을 피한다), 아니면 10분 뒤.
fn next_spec(now: f64, ok: bool) -> f64 { if ok { ((now - 1800.0) / 86400.0).floor() * 86400.0 + 86400.0 + 1800.0 } else { now + 600.0 } }

/// 뜰 때와 날마다 명세를 다시 만든다 — 내용이 같으면 파일을 건드리지 않아 엔진이 다시 뜨지 않는다. 같은 오류는 한 번만 알린다.
fn keep_specs(config: String, state: String) {
    let a: HashMap<String, String> = [("out", format!("{state}/rust")), ("data", state.clone()), ("config", config)].map(|(k, v)| (k.to_string(), v)).into();
    let (mut at, mut last) = (0.0, String::new());
    while !live::STOP.load(Ordering::SeqCst) {
        let now = at_runtime::ledger::now_s();
        if now >= at {
            let r = std::panic::catch_unwind(|| at_engines::boot::command(&a)).unwrap_or_else(|_| Err("panic".into()));
            at = next_spec(now, r.is_ok());
            let e = r.err().unwrap_or_default();
            if !e.is_empty() { eprintln!("error: engine specs: {e}") }
            if e.is_empty() || e == last { last = e } else { match desk::alert(&PathBuf::from(&state), now, "error", &format!("not every engine spec could be made (going on with the previous ones, trying again every 10 minutes): {e}")) { Ok(()) => last = e, Err(x) => eprintln!("error: {x}") } }      // an alert that could not be left is tried again next time
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// 새로 더한 엔진의 명세는 keep_specs 가 이제 쓴다 — 기다리지 않으면 첫 읽기가 오류를 남기고 배포가 그것을 실패로 읽는다(12-27 Triple RSI). 시간이 지나도 없으면 그대로 가서 오류로 알린다.
fn wait_files(l: &[PathBuf], s: f64) {
    let t = std::time::Instant::now();
    while !live::STOP.load(Ordering::SeqCst) && t.elapsed().as_secs_f64() < s && l.iter().any(|p| !p.exists()) { std::thread::sleep(std::time::Duration::from_millis(100)) }
}

/// 데스크(at_runtime::desk): 매매 밖의 일.
fn desk(a: &HashMap<String, String>) -> Result<(), String> {
    let get = |k: &str| a.get(k).cloned().ok_or_else(|| format!("--{k} is needed"));
    let list = |k: &str| -> Result<Vec<String>, String> { Ok(get(k)?.split(',').filter(|x| !x.is_empty()).map(String::from).collect()) };
    live::catch_signals();
    if let Some(c) = a.get("config").cloned() { let s = get("state")?; std::thread::spawn(move || keep_specs(c, s)); }
    let q = Quotes::new(&get("md")?);
    let specs: Vec<PathBuf> = list("specs")?.into_iter().map(PathBuf::from).collect();
    if a.contains_key("config") { wait_files(&specs, 60.0) }
    let mut d = Desk::new(desk::Cfg { specs, state: get("state")?.into(), logs: get("logs")?.into(), owner: get("owner")?, duties: list("duties")? }, Box::new(move || q.fx()))?;
    while !live::STOP.load(Ordering::SeqCst) {
        d.step(at_runtime::ledger::now_s());
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    Ok(())
}

fn main() {
    let r = args().and_then(|(mode, a)| match mode.as_str() { "replay" => replay(&a), "run" => run(&a), "desk" => desk(&a), "spec" => at_engines::boot::command(&a), m => Err(format!("unknown mode {m}")) });
    if let Err(e) = r { eprintln!("error: {e}"); std::process::exit(1) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use at_runtime::risk::L0;

    #[test]
    fn engines_share_the_first_limits() {
        let mk = || Arc::new(Mutex::new(Limits::new("x".into(), L0 { max_orders_per_minute: 1, max_notional_per_coin_usd: 1.0 })));
        let (all, mut a, mut b) = (OnceLock::new(), mk(), mk());
        share(&mut a, &all);
        share(&mut b, &all);
        assert!(Arc::ptr_eq(&a, &b));
    }

    #[test]
    fn specs_are_remade_at_half_past_midnight_utc() {
        let day = 20_000.0 * 86400.0;
        for (now, want) in [(0.0, 1800.0), (1799.0, 1800.0), (1800.0, 88200.0), (50_000.0, 88200.0)] { assert_eq!(next_spec(day + now, true), day + want, "{now}") }
        assert_eq!(next_spec(day, false), day + 600.0);
    }

    #[test]
    fn the_desk_waits_for_the_spec_of_a_new_engine() {
        let p = std::env::temp_dir().join(format!("at_bot_spec_{}", std::process::id()));
        let q = p.clone();
        let w = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(300)); std::fs::write(q, "{}").unwrap() });
        wait_files(&[p.clone()], 30.0);
        assert!(p.exists());
        w.join().unwrap();
        std::fs::remove_file(&p).unwrap();
        let t = std::time::Instant::now();
        wait_files(&[p], 0.3);
        assert!((0.3..5.0).contains(&t.elapsed().as_secs_f64()), "goes on after waiting when it never appears");
    }

    #[test]
    fn a_signal_that_cannot_be_read_is_not_a_quiet_day() {
        let d = std::env::temp_dir().join(format!("at_bot_ready_{}", std::process::id()));
        std::fs::create_dir_all(d.join("dir")).unwrap();
        let p = d.join("x.ready.json");
        assert_eq!(ready_until(&p), Ok(Default::default()), "no signal yet");
        for bad in ["", "{\"until\": \"2026-12", "{}", r#"{"until": null}"#, r#"{"until": "tomorrow"}"#] {
            std::fs::write(&p, bad).unwrap();
            assert!(ready_until(&p).is_err(), "{bad}");
        }
        assert!(ready_until(&d.join("dir")).is_err(), "it is there but cannot be read");
        let good = r#"{"until": "2026-12-24"}"#;
        std::fs::write(&p, good).unwrap();
        assert_eq!(ready_until(&p), Ok((good.into(), "2026-12-24".into())));
        std::fs::remove_dir_all(d).unwrap();
    }
}
