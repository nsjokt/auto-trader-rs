//! 알림(D10·D13·D17·D23)과 생존 줄(D28·D29) — core/rust_seat 의 Told·Follower·Seat._report, coordinator 의 상태 알림·생존 신호를 옮긴 것.
use super::{alert, event, put, Cx, Spec};
use crate::ledger::{Db, Res};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::Path;

const STEP_S: f64 = 5.0;                // rust_seat.STEP_S
const READY_S: f64 = 30.0;              // rust_seat.READY_S
const GONE_S: f64 = 75.0;               // 봇은 60초(COVER_AFTER_S)에 대신 감시를 시작하고 스스로 알린다 — 그 뒤에도 빈 자리만 여기서 알린다
const HEARTBEAT_S: f64 = 3600.0;        // config heartbeat.interval_min 60
const ALIVE_S: f64 = 60.0;
const LINE_EVERY: u64 = 5;            // 생존 줄은 5분에 한 번 — 대조 감시(parity)는 15분 넘게 비면 그동안 매매가 멈춘 것으로 본다
const LOG_MAX: u64 = 6 << 20;           
const BLIND: [&str; 2] = ["waiting for quotes", "save failed"];
const WATCHING: [&str; 2] = ["running", "covering"];
const COVERED: &str = "Python only covers the watch over exits";
const SLOT: &str = "desk_tell";

/// st = 전한 상태 {issues: {엔진: {reason, since}}, gone: {엔진: 때}, open: {엔진: 보유가 있나}, state: 계좌 상태, beat: 생존 신호를 보낸 때}. 재시작이 같은 말을 다시 하지 않게 원장에도 둔다.
#[derive(Default)]
pub struct Tell { at: f64, st: Option<Value>, started: bool, alive_at: f64, lines: u64 }

impl Tell {
    pub fn step(&mut self, cx: &Cx) -> Res<()> {
        if cx.now - self.at < STEP_S { return Ok(()) }
        self.at = cx.now;
        let old = match self.st.take() { Some(s) => s, None => cx.l.strategy_state(SLOT)?.filter(Value::is_object).unwrap_or_else(|| json!({"issues": {}, "gone": {}, "open": {}})) };
        let mut st = old.clone();
        let r = self.all(cx, &mut st);
        let saved = if st != old { cx.l.save_strategy_state(SLOT, &st, &super::iso(cx.now)) } else { Ok(()) };
        self.st = Some(st);      // 저장에 실패해도 이미 한 말은 기억한다
        r.and(saved)
    }

    fn all(&mut self, cx: &Cx, st: &mut Value) -> Res<()> {
        let names: Vec<&str> = cx.specs.iter().filter(|s| s.coin()).map(|s| s.name.as_str()).collect();
        if !self.started {
            let (msg, data, now) = (format!("Bot started with {} engines", names.len()), json!({"engines": names}), cx.now);
            cx.l.write(Db::Trades, Box::new(move |t| event(t, now, "bot_start", None, None, "info", &msg, &data)))?;
            self.started = true;
        }
        let mut r = Ok(());
        for s in cx.specs.iter().filter(|s| s.coin() || s.own()) {
            r = r.and(told(cx, s));                                    // 한 엔진의 알림 칸이 깨져도 다른 엔진의 말은 전한다
            let (was, now_is) = (st["issues"][&s.name]["reason"].as_str().map(String::from), if s.own() { Some(alone(cx, s, st)) } else { seat(cx, s, st)? });
            let Some(is) = now_is else { continue };
            if is == was { continue }
            match &is {
                Some(x) if x == COVERED => {}                          // 대신 감시를 시작한 봇이 스스로 알렸다
                Some(x) => alert(cx.state, cx.now, if s.own() { "error" } else { "warning" }, &format!("{}: {x}", s.name))?,
                None if s.own() => {}
                None => alert(cx.state, cx.now, "warning", &format!("{}: back to normal", s.name))?,
            }
            match is { Some(x) => st["issues"][&s.name] = json!({"reason": x, "since": cx.now.round()}), None => { st["issues"].as_object_mut().map(|o| o.remove(&s.name)); } }
        }
        let (state, reason, by) = cx.l.trading_state()?;
        if st["state"] != state.as_str() {
            if let (Some(last), true) = (st["state"].as_str(), by != "dd_guard") {      // 낙폭 감시가 바꾼 것은 그쪽이 알린다
                alert(cx.state, cx.now, "warning", &format!("🛡️ Trading state: {last} → **{state}** (by {by})\nreason: {reason}"))?;
            }
            st["state"] = state.into();
        }
        if cx.now - st["beat"].as_f64().unwrap_or(0.0) >= HEARTBEAT_S {
            alert(cx.state, cx.now, "info", &format!("💓 heartbeat desk — engines={}", names.len()))?;
            st["beat"] = cx.now.into();
        }
        r
    }

    /// 생존 줄과 저하 목록. 줄 모양 = core/market_clock 의 하트비트(healthcheck_bot·대조 감시·화면이 이 모양을 읽는다).
    pub fn alive(&mut self, cx: &Cx, logs: &Path) -> Res<()> {
        if cx.now - self.alive_at < ALIVE_S { return Ok(()) }
        self.alive_at = cx.now;
        let on: Vec<&Spec> = cx.specs.iter().filter(|s| s.coin() && s.rust()).collect();
        if !on.is_empty() && on.iter().all(|s| s.status(cx.now, ALIVE_S).is_some()) {
            self.lines += 1;
            if self.lines % LINE_EVERY == 1 { line(logs, cx.now, "INFO", &format!("core.market_clock: ChartClock heartbeat: {} ticks (total), {} engines this tick (exits/continuous entries)", self.lines, on.len()))? }
        }
        let bad = cx.l.strategy_state(SLOT)?.map(|v| v["issues"].clone()).unwrap_or_else(|| json!({}));
        put(&cx.state.join("exec_timing.json"), &json!({"updated": cx.now, "bar": {}, "tick": {}, "prewarm": {}, "passes": [], "degraded": bad, "mem": mem()}))
    }
}

/// 상태 파일의 알림(notes)을 한 번씩. 전한 시각(.told)은 봇과 같은 파일 — 어느 쪽이 이어받아도 같은 말을 다시 하지 않는다.
fn told(cx: &Cx, s: &Spec) -> Res<()> {
    let p = s.beside(".told");
    let save = |t: f64| { let tmp = p.with_extension("told.desk"); std::fs::write(&tmp, format!("{t:?}")).and_then(|_| std::fs::rename(&tmp, &p)).map_err(|e| format!("{}: {e}", p.display())) };
    let last = match std::fs::read_to_string(&p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return save(cx.now),                        // 처음 보는 엔진 = 지금부터
        Err(e) => return Err(format!("{}: {e}", p.display())),
        Ok(x) => x.trim().parse::<f64>().ok().filter(|t| t.is_finite()).unwrap_or(f64::NEG_INFINITY),      // 깨짐 = 남은 알림(10개까지)을 모두 다시 — 잃는 것보다 낫다
    };
    let notes: Vec<(f64, String)> = match s.status(cx.now, f64::INFINITY).map(|v| v["notes"].clone()) {
        None | Some(Value::Null) => vec![],
        Some(v) => serde_json::from_value(v).map_err(|e| format!("odd shape in the alerts of {}: {e}", s.name))?,
    };
    let mut new: Vec<_> = notes.into_iter().filter(|n| n.0 > last).collect();
    new.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (t, msg) in &new {
        if let Err(e) = alert(cx.state, cx.now, "error", &format!("{}: {msg}", s.name)) {
            if let Some(x) = new.iter().rev().find(|n| n.0 < *t) { save(x.0)? }      // 앞에서 한 말은 적고 나간다(같은 시각이 둘이면 다시 — 잃는 것보다 낫다)
            return Err(e)
        }
    }
    new.last().map_or(Ok(()), |n| save(n.0))
}

/// 코인 엔진의 문제(바깥 None = 아직 모른다, 그대로 둔다).
fn seat(cx: &Cx, s: &Spec, st: &mut Value) -> Res<Option<Option<String>>> {
    if !s.rust() { return Ok(st["issues"].as_object_mut().and_then(|o| o.remove(&s.name)).and(None)) }      // 설정에서 꺼져 쉬는 엔진(보유 없음 — boot.rs retire)
    let (row, status) = (cx.l.lease_row(&s.name)?.filter(|r| cx.now - r.2 < super::TTL_S), s.status(cx.now, READY_S));
    if let Some((_, runtime, _)) = &row {
        st["gone"].as_object_mut().map(|o| o.remove(&s.name));
        return Ok(Some(match &status {
            _ if runtime != "rust" => Some(COVERED.into()),
            Some(v) => v["fault"].as_str().map(|f| format!("Rust engine stopped new entries: {f}")),
            None => Some("the Rust engine's status file stopped changing".into()),
        }));
    }
    let gone = st["gone"][&s.name].as_f64().unwrap_or(cx.now);
    st["gone"][&s.name] = gone.into();
    Ok((cx.now - gone >= GONE_S).then(|| Some("the Rust engine is stopped — and no program covers for it. Check rustbot and rustguard".into())))
}

/// 수동 모의 주문: 원장이 따로라 상태 파일만 본다(rust_seat.Follower).
fn alone(cx: &Cx, s: &Spec, st: &mut Value) -> Option<String> {
    let v = s.status(cx.now, f64::INFINITY).unwrap_or_default();      // 없음·깨짐 = 멈춤으로 본다(봇의 Follower 와 같이)
    let (state, fresh) = (v["state"].as_str().unwrap_or("running"), cx.now - v["now"].as_f64().unwrap_or(0.0) < 60.0);
    if let (true, Some(o)) = (WATCHING.contains(&state), v["open"].as_array()) { st["open"][&s.name] = (!o.is_empty()).into() }      // 기동 중·저장 실패 때의 빈 목록은 '보유 없음'이 아니다
    if st["open"][&s.name] == true && (!fresh || BLIND.contains(&state)) {
        return Some(format!("the Rust engine {} while it holds something (money in transit counts). Check rustbot and rustguard", if fresh { format!("cannot watch ({state})") } else { "is stopped".into() }));
    }
    v["fault"].as_str().map(|f| format!("Rust engine error — {f}"))
}

/// logs/bot.log 한 줄(파이썬 logging 모양, UTC).
fn line(logs: &Path, now: f64, level: &str, text: &str) -> Res<()> {
    let p = logs.join("bot.log");
    let e = |x: std::io::Error| format!("{}: {x}", p.display());
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > LOG_MAX) {
        for i in (1..5).rev() { let _ = std::fs::rename(logs.join(format!("bot.log.{i}")), logs.join(format!("bot.log.{}", i + 1))); }      // 없는 번호는 건너뛴다
        std::fs::rename(&p, logs.join("bot.log.1")).map_err(e)?;
    }
    let ms = (now * 1000.0) as i64;
    let at = format!("{},{:03}", &at_core::fill::py_naive_str(ms * 1000)[..19], ms % 1000);
    std::fs::OpenOptions::new().create(true).append(true).open(&p).and_then(|mut f| f.write_all(format!("{at} [{level}] {text}\n").as_bytes())).map_err(e)
}

/// 메모리 여유(core/market_clock.mem_status). 리눅스가 아니면 없음.
fn mem() -> Value {
    let t = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kb = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)?.trim_start_matches(':').split_whitespace().next()?.parse::<i64>().ok());
    match (kb("MemTotal"), kb("MemAvailable")) { (Some(a), Some(b)) => Value::Object(Map::from_iter([("total_mb".into(), (a / 1024).into()), ("available_mb".into(), (b / 1024).into())])), _ => Value::Null }
}
