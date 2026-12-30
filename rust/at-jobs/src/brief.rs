//! 아침 브리핑(07:00) → reports/morning_briefing/{latest.json, latest.md, 날짜.md}. 관제판(board.py brief)이 latest.json 을 읽는다. scripts/morning_briefing.py 에서 옮김.
//! 원장의 숫자는 여기서 세고, 주식 지갑·수동 주문·안전장치 판정은 화면 서버의 관제판 칸에서 받는다 — 같은 판정을 두 번 만들지 않는다. 화면 서버가 안 되면 그 사실을 '볼 것'에 적는다.
//! 요약 = claude 프로그램(구독 로그인). 못 받으면 까닭을 적고 나머지는 그대로 낸다.
use crate::web::{json, Get};
use crate::{report, Res};
use at_runtime::replay::iso_naive;
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::fs::{self, File};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SYSTEM: &str = "You are the observation assistant of an automatic trading system. You give no advice to buy or sell. Summarise the present state briefly, from the given data only. Do not make up numbers; say so when you do not know something. Do not work out new totals or ratios, only copy values that are in the data.";
const ASK: &str = "Summarise the following portfolio snapshot in at most 10 lines: one line on the whole, one line per strategy, one line on what to watch out for.\n";
const ABOUT: &str = "capital_usd, totals and engines cover the coin wallets only (capital_usd = starting capital). A holding that names a wallet is that wallet's money and is not compared with capital_usd";
/// 구독 로그인만 쓴다 — 키가 보이면 프로그램이 그쪽(쓴 만큼 내는 요금)을 먼저 잡는다.
const KEYS: [&str; 4] = ["GEMINI_API_KEY", "GOOGLE_API_KEY", "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"];

fn r2(x: f64) -> f64 { (x * 100.0).round() / 100.0 + 0.0 }
fn strs(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect() }

/// 원장 요약 + 화면 서버가 준 주식·수동 보유. 손익의 날 수 = 지금부터 거꾸로 24시간씩.
pub fn snapshot(root: &Path, now: f64, board: &dyn Fn(&str) -> Res<Value>) -> Res<Value> {
    let c = report::ledger(root)?;
    let e = |x: rusqlite::Error| format!("ledger read: {x}");
    let since = |d: f64| iso_naive(((now - d * 86400.0) * 1e6) as i64);
    let own = format!("NOT ({})", crate::judge::TRADES_ONLY);      // 이자·자금 이동은 전략 손익이 아니다
    let mut totals = Map::new();
    for d in [1, 7, 30, 90] {
        let (p, n, f): (f64, i64, f64) = c.query_row(&format!("SELECT COALESCE(SUM(CASE WHEN {own} THEN 0.0 ELSE pnl_usd END), 0.0), COALESCE(SUM(NOT {own}), 0), COALESCE(SUM(CASE WHEN {own} THEN pnl_usd END), 0.0) FROM trades WHERE closed_at >= ?"), [since(d as f64)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(e)?;
        totals.insert(format!("d{d}"), json!({"pnl": r2(p), "n": n, "floor_pnl": r2(f)}));
    }
    let list = |c: &Connection, sql: &str, p: &[&str], f: &dyn Fn(&rusqlite::Row) -> rusqlite::Result<Value>| -> Res<Vec<Value>> { c.prepare(sql).and_then(|mut q| q.query_map(rusqlite::params_from_iter(p), |r| f(r))?.collect()).map_err(e) };
    let strategies = list(&c, "SELECT engine, COUNT(*), SUM(pnl_usd) FROM trades WHERE closed_at >= ? GROUP BY engine ORDER BY engine", &[&since(30.0)], &|r| Ok(json!({"engine": r.get::<_, String>(0)?, "n30": r.get::<_, i64>(1)?, "pnl30": r2(r.get(2)?)})))?;
    let mut open = list(&c, "SELECT engine, symbol, size_usd FROM open_positions", &[], &|r| Ok(json!({"engine": r.get::<_, String>(0)?, "symbol": r.get::<_, String>(1)?, "size": r2(r.get(2)?)})))?;
    let paused = list(&c, "SELECT engine_name, paused_reason FROM engine_control WHERE paused_reason <> '' AND paused_reason NOT LIKE 'reconcile:%'", &[], &|r| Ok(json!({"engine": r.get::<_, String>(0)?, "reason": r.get::<_, String>(1)?})))?;
    let mut unread = vec![];
    let mut noted = vec![];
    let part = |panel: &str, key: &str| board(panel).and_then(|v| if v[key].is_array() { Ok(v) } else { Err(format!("the web server's answer has no {key}")) });      // an empty list and 'not in the answer' are different things
    match part("positions", "equity") {
        Ok(v) => {
            for p in v["equity"].as_array().into_iter().flatten() { open.push(json!({"engine": p["engine"], "symbol": p["symbol"], "size": p["usd"], "wallet": "stock paper wallet"})) }
            unread.extend(strs(&v["unread"]));
            noted.extend(strs(&v["noted"]));
        }
        Err(e) => unread.push(format!("stock paper wallet — {e}")),
    }
    match part("manual", "positions") {
        Ok(v) => for p in v["positions"].as_array().into_iter().flatten() { open.push(json!({"engine": "manual paper orders", "symbol": p["symbol"], "size": p["size_usd"], "wallet": "manual paper wallet"})) },
        Err(e) => unread.push(format!("manual paper orders — {e}")),
    }
    let cfg = fs::read_to_string(root.join("config.yaml")).map_err(|e| format!("config.yaml: {e}"))?;
    let mode = cfg.lines().find_map(|l| l.strip_prefix("mode:")).and_then(|v| v.split('#').next()).ok_or("config.yaml has no mode")?;
    let mut s = json!({"date": format!("{}+09:00", &iso_naive(((now + 9.0 * 3600.0) * 1e6) as i64)[..16]), "mode": mode.trim().trim_matches('"'), "capital_usd": report::setting(root, "account", "initial_capital_usd")?,
                       "strategies": strategies, "paused": paused, "open": open, "totals": totals, "about": ABOUT});
    if !unread.is_empty() { s["unread"] = json!(unread) }
    if !noted.is_empty() { s["noted"] = json!(noted) }
    Ok(s)
}

/// 볼 것(어긋난 안전장치·못 읽은 것) · 지켜볼 것(못 잰 것·보유·멈춘 전략) · 넘길 것(지켜진 것). 지금 돌지 않는 전략의 옛 정지 기록은 뺀다.
fn triage(s: &Value, safety: &Res<Value>, engines: &HashSet<String>) -> Value {
    let empty = vec![];
    let items = safety.as_ref().ok().and_then(|v| v["items"].as_array()).unwrap_or(&empty);
    let pick = |want: Value| items.iter().filter(move |i| i["ok"] == want).map(|i| format!("{} — {}", i["text"].as_str().unwrap_or("?"), i["detail"].as_str().unwrap_or(""))).collect::<Vec<_>>();
    let (mut look, mut watch) = (pick(false.into()), pick(Value::Null));
    if items.is_empty() { look.push(format!("could not check the safety devices: {}", safety.as_ref().err().map_or("the list is empty", String::as_str))) }
    look.extend(strs(&s["unread"]).iter().map(|x| format!("could not read the holdings: {x}")));
    watch.extend(s["open"].as_array().unwrap().iter().map(|p| format!("holding {} ${} ({})", p["symbol"].as_str().unwrap_or("?"), p["size"].as_f64().map_or("?".into(), |x| crate::pricealert::num_text(x.round())), p["engine"].as_str().unwrap_or("?"))));
    watch.extend(strs(&s["noted"]));
    watch.extend(s["paused"].as_array().unwrap().iter().filter(|p| engines.contains(p["engine"].as_str().unwrap())).map(|p| format!("new entries stopped {} — {}", p["engine"].as_str().unwrap(), p["reason"].as_str().unwrap())));
    json!({"look": look, "watch": watch, "skip": pick(true.into())})
}

/// 글 안의 숫자(쉼표는 뺀다).
fn numbers(t: &str) -> Vec<String> {
    let t = t.replace(',', "");
    let (b, mut out, mut i) = (t.as_bytes(), vec![], 0);
    let run = |mut j: usize| { while j < b.len() && b[j].is_ascii_digit() { j += 1 } j };
    while i < b.len() {
        let s = if b[i] == b'-' { i + 1 } else { i };
        let mut j = run(s);
        if j == s { i += 1; continue }
        if b.get(j) == Some(&b'.') && run(j + 1) > j + 1 { j = run(j + 1) }
        out.push(t[i..j].to_string());
        i = j;
    }
    out
}
/// 요약의 숫자(소수이거나 두 자리 이상) 가운데 스냅샷의 어떤 값을 같은 자릿수로 반올림해도 안 나오는 것.
pub fn made_up(text: &str, s: &Value) -> Vec<String> {
    let have: Vec<f64> = numbers(&s.to_string()).iter().filter_map(|x| x.parse().ok()).collect();
    let mut out: Vec<String> = vec![];
    for n in numbers(text) {
        let d = n.split_once('.').map_or(0, |x| x.1.len());
        if (d == 0 && n.trim_start_matches('-').len() < 2) || out.contains(&n) { continue }
        let x: f64 = n.parse().unwrap();
        if !have.iter().any(|v| [*v, -*v].iter().any(|v| format!("{v:.d$}").parse::<f64>() == Ok(x))) { out.push(n) }
    }
    out
}

extern "C" { fn kill(pid: i32, sig: i32) -> i32; }
/// 구독 CLI 한 번 — 빈 임시 폴더에서, 표준입력 없이, 준 환경변수를 빼고. (표준출력, 표준오류). 시간을 넘기면 자식까지 끄고 오류.
pub fn cli(bin: &str, args: &[&str], drop: &[&str], limit: Duration) -> Res<(String, String)> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let id = std::process::id() ^ N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) << 24;
    let (dir, at) = (std::env::temp_dir().join(format!("tmp{id:08x}")), |k: &str| std::env::temp_dir().join(format!("at_cli_{id:08x}.{k}")));      // 폴더 이름은 모델에게 보일 수 있다 — 뜻 없는 이름으로
    let e = |x: std::io::Error| format!("{bin}: {x}");
    let go = || -> Res<(String, String)> {
        fs::create_dir_all(&dir).map_err(e)?;
        let (out, err) = (at("out"), at("err"));      // 파일로 받는다 — 파이프는 차면 서로 기다린다
        let mut c = Command::new(bin);
        c.args(args).current_dir(&dir).stdin(Stdio::null()).stdout(File::create(&out).map_err(e)?).stderr(File::create(&err).map_err(e)?).process_group(0);
        for k in drop { c.env_remove(k); }
        let (mut p, end) = (c.spawn().map_err(e)?, Instant::now() + limit);
        while p.try_wait().map_err(e)?.is_none() {
            if Instant::now() > end {
                unsafe { kill(-(p.id() as i32), 9); }
                let _ = p.wait();      // 방금 죽인 것을 거둘 뿐 — 알릴 것은 시간 초과다
                return Err(format!("응답 없음 {}초", limit.as_secs()));      // Korean on purpose: the LLM ledgers store this text (frozen until their verdict)
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let read = |p: &Path| fs::read(p).map(|b| String::from_utf8_lossy(&b).trim().to_string()).map_err(e);
        Ok((read(&out)?, read(&err)?))      // 종료 코드는 보지 않는다 — claude 는 실패를 답의 is_error 로 말하고, 부르는 쪽이 그것을 본다
    };
    let r = go();
    let _ = (fs::remove_dir_all(&dir), fs::remove_file(at("out")), fs::remove_file(at("err")));      // 임시 파일 — 남아도 답과 무관
    r
}
/// 끝 300자.
pub fn tail(s: &str) -> String { let n = s.chars().count(); s.chars().skip(n.saturating_sub(300)).collect() }

/// claude -p 한 번 — 내장 도구 끔 · 설정과 훅 안 읽음 · 빈 폴더 · 구독 로그인만.
pub fn claude(bin: &str, model: &str, prompt: &str, limit: Duration) -> Res<String> {
    let (raw, err) = cli(bin, &["-p", prompt, "--model", model, "--output-format", "json", "--tools", "", "--no-session-persistence", "--setting-sources", ""], &KEYS, limit).map_err(|e| if e.starts_with("응답 없음") { format!("no answer for {} s", limit.as_secs()) } else { e })?;
    let v: Value = serde_json::from_str(&raw).map_err(|_| format!("claude failed: {}", tail(if raw.is_empty() { &err } else { &raw })))?;
    if v["is_error"] == true || v["subtype"] != "success" { return Err(format!("claude failed: {}", tail(v["result"].as_str().unwrap_or("no reason")))) }
    v["result"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(String::from).ok_or_else(|| "empty answer".into())
}

fn md(s: &Value, sorted: &Value, summary: &str, error: &Option<String>, odd: &[String]) -> String {
    let list = |v: Vec<String>| if v.is_empty() { "- none\n".to_string() } else { v.iter().map(|x| format!("- {x}\n")).collect() };
    let mut o = format!("# Morning Brief — {}\n", s["date"].as_str().unwrap());
    for (k, t) in [("look", "Look at"), ("watch", "Keep an eye on"), ("skip", "Fine")] { o += &format!("\n## {t}\n{}", list(strs(&sorted[k]))) }
    if !summary.is_empty() {
        o += &format!("\n## Summary\n{summary}\n");
        if !odd.is_empty() { o += &format!("⚠️ numbers that are not in the snapshot: {}\n", odd.join(", ")) }
    } else if let Some(e) = error { o += &format!("\n## Summary\n- ⚠️ LLM summary not received: {e}\n") }
    let row = |k: &str, t: &str| { let v = &s["totals"][k]; format!("{t}: {:+.2} USD ({} trades)", v["pnl"].as_f64().unwrap(), v["n"]) };
    o += &format!("\n## P&L\n{}", list(vec![row("d1", "24 hours"), row("d7", "7 days"), row("d30", "30 days"), row("d90", "90 days")]));
    let of = |k: &str, f: &dyn Fn(&Value) -> String| list(s[k].as_array().unwrap().iter().map(f).collect());
    if s["unread"].is_null() || s["open"][0].is_object() { o += &format!("\n## Open positions\n{}", of("open", &|p| format!("{} {} ${}", p["engine"].as_str().unwrap_or("?"), p["symbol"].as_str().unwrap_or("?"), if p["size"].is_null() { "?".into() } else { p["size"].to_string() }))) }
    o + &format!("\n## Paused\n{}\n_mode={}_\n", of("paused", &|p| format!("{}: {}", p["engine"].as_str().unwrap(), p["reason"].as_str().unwrap())), s["mode"].as_str().unwrap())
}

/// 물음 → 답.
pub type Ask<'a> = &'a dyn Fn(&str) -> Res<String>;
/// llm 이 None = 연결 안 함(LLM_MODEL 이 빔) — 오류가 아니다.
pub fn run(root: &Path, base: &str, now: f64, get: Get, llm: Option<Ask>) -> Res<String> {
    let board = |panel: &str| json(get, &format!("{base}/api/v2/board/{panel}"));
    let s = snapshot(root, now, &board)?;
    let (mut summary, mut error, mut odd) = (String::new(), None, vec![]);
    match llm.map(|f| f(&format!("{SYSTEM}\n\n{ASK}{}", s.to_string().chars().take(6000).collect::<String>()))) {
        Some(Ok(t)) => { odd = made_up(&t, &s); summary = t }
        Some(Err(e)) => error = Some(e),
        None => {}
    }
    let (mut engines, mut lost) = (HashSet::new(), vec![]);
    for p in report::files(&root.join("data/rust"), ".spec.json")? {
        match at_engines::spec::read_json(&p).and_then(|v| v["name"].as_str().map(String::from).ok_or_else(|| format!("{}: no name", p.display()))) { Ok(n) => { engines.insert(n); } Err(e) => lost.push(format!("engine spec — {e}")) }
    }
    let safety = board("safety");
    let sorted = triage(&s, &safety, &engines);
    let dir = root.join("reports/morning_briefing");
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let text = md(&s, &sorted, &summary, &error, &odd);
    crate::replace(&dir.join(format!("{}.md", &s["date"].as_str().unwrap()[..10])), &text)?;
    crate::replace(&dir.join("latest.md"), &text)?;
    crate::replace(&dir.join("latest.json"), &json!({"snapshot": s, "summary": summary, "error": error, "odd": odd, "sorted": sorted}).to_string())?;
    let mut bad: Vec<String> = error.into_iter().map(|e| format!("LLM summary — {e}")).collect();
    if let Err(e) = safety { bad.push(format!("safety devices — {e}")) }
    bad.extend(strs(&s["unread"]));
    bad.extend(lost);
    if bad.is_empty() { Ok(format!("briefing saved (LLM {})", if summary.is_empty() { "none" } else { "yes" })) } else { Err(format!("briefing saved, but some parts are missing — {}", bad.join(" · "))) }
}
