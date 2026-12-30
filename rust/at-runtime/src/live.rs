//! 상시 실행 루프(M89 P2a 7-2) — 엔진 하나를 라이브로 돈다. 규칙 = docs/2026-12-22-rust-library-review-2.md "7-2 에 넣을 규칙".
//!   리스를 잡고 → 원장 복원 → 봉 마감 판단·틱 감시. 순서 = 종료·리스 > 청산 감시 > 봉 판단.
//!   밀린 봉·틱은 몰아서 하지 않는다(가장 최근 것 한 번). 리스를 잃으면 오류로 끝난다(재시작이 새로 복원).
//! 시계는 갈아 끼운다: Wall = 실제, Sim = 잠들면 그만큼 가상 시간이 간다(같은 루프를 Python 리플레이와 대조하려고).
use crate::clock::bar_index;
use crate::replay::{Ctx, Engine, CONTROL_S, MARGIN_S};
use at_core::guard::evaluate_tick;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub type Res<T> = Result<T, String>;

pub enum Time { Wall, Sim(f64) }

impl Time {
    pub fn now(&self) -> f64 { match self { Time::Wall => crate::ledger::now_s(), Time::Sim(t) => *t } }
    fn sleep(&mut self, s: f64) { match self { Time::Wall => std::thread::sleep(Duration::from_secs_f64(s)), Time::Sim(t) => *t += s } }
}

pub struct Cfg {
    pub owner: String,
    pub close_delay: f64,
    pub tick_s: f64,              // 틱 감시 간격(Python tick_interval_sec)
    pub hb_s: f64,                // 리스 하트비트
    pub ttl_s: f64,               // 리스 만료(core/engine_lease.TTL_S)
    pub poll_s: f64,
    pub mine: bool,               // 명세 runtime 이 rust(또는 없음 = 시험)
    pub px_fail_s: f64,           // 보유 중 가격을(청산할 때는 호가까지) 이만큼 못 받으면 알린다. 아무 종목도 안 보이면 자리를 내놓고 끝난다 → 둘째 프로그램이 맡는다
    pub hold: Option<String>,     // 봇의 기동 대사가 원장·지갑 불일치를 찾음(명세 hold) → 새 진입만 막는다, 청산은 그대로
    pub window: (Option<f64>, Option<f64>),   // 전략 기간(epoch 초, 시작 포함·끝 제외) — 밖이면 새 진입만 막는다
    pub spec: Option<(PathBuf, String)>,   // 읽은 명세. 파일이 바뀌면 끝난다(재시작이 새 설정으로)
    pub fire_on_start: bool,      // 기동 직후 최근 봉 한 번 평가(Python BarScheduler 와 같음)
    pub status: Option<PathBuf>,
    pub end: Option<f64>,         // 가상 시계만
    pub cover: Option<Cover>,     // 있으면 둘째 프로그램: 본 프로그램의 자리가 비었을 때 청산만 대신한다(M102.1 ①)
}

/// 둘째 프로그램. back = 자리를 마지막으로 돌려준 때(epoch 초, 0 = 없음·그 뒤 본 프로그램이 운영하는 것을 봄).
#[derive(Clone)]
pub struct Cover { pub after_s: f64, pub back: Arc<AtomicU64> }
/// 돌려줬는데 본 프로그램이 운영까지 못 가고 또 비면 그때부터 이만큼은 돌려주지 않는다 — 주고받기를 되풀이하면 그 사이마다 감시가 빈다.
const BACK_S: f64 = 600.0;
pub const COVERING: &str = "covering";
/// 본 프로그램이 스스로 알린 '감시 못 함' — 빈 자리를 after_s 만큼 기다릴 까닭이 없다.
const BLIND: [&str; 2] = ["waiting for quotes", "save failed"];
/// 시세 서비스가 이만큼 끊겨 있으면 새 진입을 막는다(직접 받은 값으로는 손절·청산만).
const MD_DOWN_S: f64 = 60.0;
const LATE_POLL_S: f64 = 5.0;            // 늦은 봉을 다시 보는 간격 — 볼 때마다 파일을 새로 읽는다(하나 12ms)

/// Why an engine switched off in the config (spec window ends at 0) may not enter — nor does it start work that prepares the next entry, such as rebalancing.
pub const CLOSED: &str = "switched off in the config — exits only";
const COVER_ONLY: &str = "the trading program is stopped — the second program covers exits only (no new entries)";
const MD_DOWN: &str = "market data service down — exits only";
/// 청산·마무리만 할 때인가. 사용자의 정지·기간 밖은 아니다(진입만 막고 재조정은 한다).
pub fn wind_down(block: Option<&str>) -> bool { matches!(block, Some(CLOSED | COVER_ONLY | MD_DOWN)) }
/// A run that ends with these words does not take the seat back at once (at-bot rests 90 seconds).
pub const HANDOVER: &str = "handing the watch over to the second program";

pub static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn on_signal(_: i32) { STOP.store(true, Ordering::SeqCst) }
extern "C" { fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize; }

/// SIGTERM(15)·SIGINT(2) → STOP. 처리기는 원자 변수 하나만 쓴다(신호 안전).
pub fn catch_signals() { unsafe { signal(15, on_signal); signal(2, on_signal); } }

/// When it cannot be read it counts as unchanged — go on with the spec already read (the watch over holdings does not stop).
fn respec(cfg: &Cfg) -> bool { cfg.spec.as_ref().is_some_and(|(p, old)| match std::fs::read_to_string(p) { Ok(s) => s != *old, Err(e) => { eprintln!("could not read the spec again {}: {e}", p.display()); false } }) }

/// 상태 파일에 지금 적힌 것(없음 = null, 깨짐 = 로그에 남기고 null — 화면용 파일이라 매매를 막지 않는다).
fn written(cfg: &Cfg) -> serde_json::Value {
    let Some(p) = &cfg.status else { return serde_json::Value::Null };
    match std::fs::read_to_string(p).map_err(|e| (e.kind() == std::io::ErrorKind::NotFound, e.to_string())).and_then(|s| serde_json::from_str(&s).map_err(|e| (false, e.to_string()))) {
        Ok(v) => v,
        Err((none, e)) => { if !none { eprintln!("could not read the status file (kept alerts and the last decision are not carried over) {}: {e}", p.display()) } serde_json::Value::Null }
    }
}
/// 다른 매매 프로그램이 자리를 쥔 동안 기다리는 쪽의 상태를 적는 파일 — 상태 파일은 자리 주인만 쓴다(둘이 번갈아 쓰면 봇·화면에 오류가 떴다 풀렸다 한다).
fn want(cfg: &Cfg) -> Option<PathBuf> { cfg.status.as_ref().map(|p| p.with_extension("want.json")) }
fn put(cfg: &Cfg, p: &std::path::Path, v: &serde_json::Value) {
    let tmp = p.with_extension(format!("{}.tmp", cfg.owner));                  // 두 프로그램이 같은 임시 파일을 쓰지 않게
    if let Err(e) = std::fs::write(&tmp, format!("{v}\n")).and_then(|_| std::fs::rename(&tmp, p)) { eprintln!("state file: {e}") }
}
/// 본 프로그램이 after 뒤에 적은 상태(내가 쓴 것은 없음). 없음·깨짐 = 말한 적 없음 — 자리는 원장의 하트비트로 판단한다.
fn said(cfg: &Cfg, p: Option<PathBuf>, after: f64) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p?).ok()?).ok()?;
    (v["owner"] != cfg.owner.as_str() && v["now"].as_f64()? > after).then(|| v["state"].as_str().map(String::from))?
}

struct Loop<'a> { cfg: &'a Cfg, late: Vec<String>, unread: bool, notes: std::cell::RefCell<Vec<(f64, String)>>, state: &'static str, last_bar: Option<i64>, errors: usize, fault: Option<String>, hb: f64, px_bad: Option<f64>, px_look: f64, px_told: f64, px: serde_json::Map<String, serde_json::Value>, margin: Option<serde_json::Value>, margin_at: f64, control_at: f64,
                  why: serde_json::Value, judged_at: Option<f64>, judged_s: Option<f64> }      // 마지막 판단: 본 조건들 · 끝난 시각 · 봉 마감부터 걸린 초(틱마다 판단하는 엔진은 없음)

impl Loop<'_> {
    fn status(&self, eng: &dyn Engine, cx: &Ctx, now: f64) {
        let Some(p) = &self.cfg.status else { return };
        let (prev, mut notes) = (written(self.cfg), self.notes.borrow_mut());
        if prev["owner"] != self.cfg.owner.as_str() { notes.extend(serde_json::from_value::<Vec<(f64, String)>>(prev["notes"].clone()).unwrap_or_default()) }      // 다른 프로그램이 남긴 알림을 덮어써 지우지 않는다(없음 = 알림 칸이 없는 상태)
        notes.extend(cx.notes.iter().cloned());
        notes.sort_by(|a, b| a.0.total_cmp(&b.0));
        notes.dedup();
        let cut = notes.len().saturating_sub(10);
        notes.drain(..cut);
        let exits: serde_json::Map<_, _> = eng.guard_targets().into_iter().map(|g| (g.pid, json!({"stop": g.pos.stop, "tp": g.pos.take_profit}))).collect();      // for the screens: not every position record holds its lines
        let v = json!({"exits": exits, "engine": eng.name(), "owner": self.cfg.owner, "state": self.state, "now": now, "last_bar": self.last_bar, "open": eng.open_ids(),
                       "engine_capital": cx.risk.engine_capital(eng.name()), "errors": self.errors, "fault": self.fault, "entry_block": cx.entry_block, "margin": self.margin, "notes": *notes, "px_bad": self.px_bad, "px": self.px,
                       "why": self.why, "judged_at": self.judged_at, "judged_s": self.judged_s});
        put(self.cfg, p, &v);
    }

    /// 원장·명세 오류 = 돈과 기록이 어긋났을 수 있다 → 새 진입을 막고(재시작까지) 청산 감시는 계속한다.
    fn failed(&mut self, what: &str, e: String) {
        self.errors += 1;
        eprintln!("error {what}: {e} — new entries blocked until a restart");
        self.fault.get_or_insert(format!("{what}: {e}"));
    }

    /// 리스 하트비트(hb_s 마다) + 명세가 바뀌었나. 오류 = 자리를 잃음·다시 시작. (따로 재면 틱 쪽 하트비트가 시각을 먼저 밀어 영영 안 본다)
    fn beat(&mut self, eng: &dyn Engine, cx: &Ctx, now: f64) -> Res<()> {
        if now - self.hb < self.cfg.hb_s { return Ok(()) }
        if !cx.ledger()?.lease_renew(eng.name(), &self.cfg.owner, now)? { return Err(format!("{}: lease lost — decisions stopped", eng.name())) }
        if respec(self.cfg) { return Err("spec changed — starting again".into()) }
        self.hb = now;
        if eng.open_ids().is_empty() { cx.md_pulse() }                         // 보유가 있으면 가격 조회로 안다 — 여기서 또 기다리면 손절 도중에 자리가 만료된다
        self.status(eng, cx, now);
        Ok(())
    }

    fn check_margin(&mut self, eng: &mut dyn Engine, cx: &mut Ctx, time: &Time) {
        self.margin_at = time.now();
        cx.clock.set(self.margin_at);
        match eng.margin(cx) { Ok(m) => self.margin = m, Err(e) => return self.failed("margin check", e) }
        if self.margin.as_ref().is_some_and(|m| m["ok"] == false) { self.margin_at = f64::NEG_INFINITY }      // 값을 못 받아 아무것도 못 봤다 → 60초 뒤가 아니라 다음 틱에 다시
    }

    fn ticks(&mut self, eng: &mut dyn Engine, cx: &mut Ctx, time: &Time) -> Res<()> {
        if !hold(eng, cx, false) { return Ok(()) }                                  // 막힌 거래소에는 30초에 한 번만 묻는다 → 그 사이에는 판단도 하지 않는다. 가격 못 받음(px_bad)도 도는 바퀴가 정한다
        let (mut bad, mut miss, mut px_now, had) = (false, vec![], serde_json::Map::new(), self.px.keys().cloned().collect::<Vec<_>>());      // 보유(포지션 id 또는 종목) → 이번 틱의 가격. 못 받은 것은 없다 — 데스크가 평가손익을 낸다(desk/account.rs)
        if cx.waiting(eng.name()) || !cx.unsold.is_empty() { cx.clock.set(time.now()); if let Err(e) = eng.redo(cx) { self.failed("order check", e) } }
        for mut g in eng.guard_targets() {
            self.beat(eng, cx, time.now())?;                                  // 가격 하나가 12초까지 걸릴 수 있다 — 보유가 여럿이면 만료를 넘긴다
            cx.clock.set(time.now());
            let px = match cx.price(&g.inst_id, &g.symbol) { Ok(p) => p, Err(e) => { eprintln!("tick price skipped {}: {e}", g.pid); bad = true; self.px.remove(&g.pid); miss.push(g.pid); continue } };
            px_now.insert(g.pid.clone(), px.into());
            let Some(ex) = evaluate_tick(&mut g.pos, px) else { continue };
            if !eng.waiting() { self.check_margin(eng, cx, time) }                       // 강제 청산이 먼저다 — 손절선과 청산가를 한 번에 넘은 가격(급등·재시작 뒤 첫 틱)을 손절로 적지 않는다
            if !eng.open_ids().contains(&g.pid) { continue }
            cx.clock.set(time.now());
            match eng.guard_close(cx, &g.pid, ex.reason) {
                Ok(()) if cx.waiting_pid(&g.pid) => {}                                 // 청산 주문의 결과를 묻는 중
                Ok(()) if eng.open_ids().contains(&g.pid) => { eprintln!("tick close did not work {} {} @ {px} — again", g.pid, ex.reason.as_str()); bad = true; miss.push(g.pid) }     // no order book comes
                Ok(()) => eprintln!("tick close {} {} @ {px}", g.pid, ex.reason.as_str()),
                Err(e) => self.failed("tick close", e),
            }
        }
        for (id, sym) in eng.held() {
            self.beat(eng, cx, time.now())?;
            match cx.price(&id, &sym) { Ok(p) => { px_now.insert(sym, p.into()); } Err(e) => { eprintln!("no price for a held symbol {sym}: {e}"); bad = true; self.px.remove(&sym); miss.push(sym) } }
        }
        self.px = px_now;
        if !self.px.keys().eq(&had) { self.status(eng, cx, time.now()) }                          // 끊긴 가격·새로 받은 가격이 다음 하트비트를 기다리지 않게
        if !eng.waiting() && time.now() - self.margin_at >= MARGIN_S { self.check_margin(eng, cx, time) }
        cx.clock.set(time.now());
        if eng.continuous() { self.set_block(eng, cx) }
        if let Err(e) = eng.on_tick(cx) { self.failed("tick", e) }
        if !cx.why.borrow().is_empty() { (self.why, self.judged_at) = (cx.why.take().into(), Some(time.now())) }      // an engine that judges on every tick
        if cx.broken.is_none() && !eng.waiting() && time.now() - self.control_at >= CONTROL_S {      // 대신 감시할 때도 이미 보낸 코인은 마무리한다. 새 재조정은 엔진이 막는다(wind_down)
            self.control_at = time.now();
            cx.clock.set(self.control_at);
            if let Err(e) = eng.control(cx, self.control_at) { self.failed("rebalancing", e) }
        }
        let now = time.now();
        let open = eng.open_ids();
        cx.unsold.retain(|p| open.contains(p));                                  // 같은 틱의 손절·강제 청산이 이미 닫았다
        bad |= eng.blocked(now) || !cx.unsold.is_empty();
        self.px_bad = if bad { self.px_bad.or(Some(now)) } else { None };
        if let Some(t) = self.px_bad.filter(|t| now - t >= self.cfg.px_fail_s && now - self.px_look >= self.cfg.px_fail_s) {
            self.px_look = now;
            if self.px.is_empty() && cx.sees_any(&eng.probe(&cx.ledger()?.open_symbols(eng.name())?)).is_err() { return Err(format!("{} s without a price or order book not received for what is held — {HANDOVER}", self.cfg.px_fail_s)) }
            if now - self.px_told >= 3600.0 {                                      // 넘겨도 나아질 것이 없다 → 쥔 채로 보이는 것을 계속 본다
                self.px_told = now;
                miss.extend(cx.unsold.iter().cloned());
                miss.dedup();
                cx.tell(format!("for {:.0} s some holdings cannot be watched or closed because a price or order book is missing — {}. The rest is still watched", now - t, if miss.is_empty() { "waiting to close".into() } else { miss.join(", ") }));
            }
        }
        Ok(())
    }

    /// 새 진입을 막을 이유(오류·정지 스위치)를 다시 본다.
    fn set_block(&self, eng: &dyn Engine, cx: &mut Ctx) {
        let (now, (a, b)) = (cx.clock.time(), self.cfg.window);
        cx.entry_block = match (&self.fault, cx.engine_paused(eng.name())) {
            _ if b == Some(0.0) => Some(CLOSED.into()),                                     // 셋이 먼저: 전략이 이 글자로 '정리만'인지 안다(wind_down)
            _ if self.cfg.cover.is_some() => Some(COVER_ONLY.into()),
            _ if cx.md_down_s() >= MD_DOWN_S => Some(MD_DOWN.into()),
            (Some(f), _) => Some(f.clone()),
            (None, _) if self.cfg.hold.is_some() || cx.hold.is_some() => self.cfg.hold.clone().or_else(|| cx.hold.clone()),
            (None, _) if a.is_some_and(|t| now < t) || b.is_some_and(|t| now >= t) => Some("outside the strategy's period (start_date, end_date)".into()),
            (None, Ok(true)) => Some("paused (engine_control)".into()),
            (None, Ok(false)) => None,
            (None, Err(e)) => Some(format!("could not read the pause switch: {e}")),
        };
    }

    fn bar(&mut self, eng: &mut dyn Engine, cx: &mut Ctx, time: &Time, close: Option<f64>) {
        let _ = hold(eng, cx, true);      // 언제나 돈다 — 이 봉의 판단은 한 번뿐이라 다음 바퀴로 미루면 빠진다
        if cx.md_down_s() >= MD_DOWN_S { cx.md_look() }
        cx.clock.set(time.now());
        self.set_block(eng, cx);
        if let Some(b) = &cx.entry_block { eprintln!("{}: no new entries: {b}", eng.name()) }
        if let Err(e) = eng.on_bar_close(cx) { self.failed("bar decision", e) }
        if eng.continuous() || (close.is_none() && cx.why.borrow().is_empty()) { return }      // 기동 직후 다시 본 봉에서 비교한 것이 없으면 재시작 전 판단을 그대로 둔다(contra 는 마감 1시간 안에만 비교)
        let now = time.now();
        let mut why = cx.why.take();
        if cx.arrived.is_some() { why = merged(&self.why, why) }
        (self.why, self.judged_at, self.judged_s) = (why.into(), Some(now), close.map(|c| ((now - c) * 10.0).round() / 10.0));
    }
}

/// 늦게 온 종목만 다시 봤다 — 제때 본 종목의 판단 값은 남긴다.
pub fn merged(old: &serde_json::Value, new: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    old.as_array().into_iter().flatten().filter(|o| !new.iter().any(|w| w["who"] == o["who"] && w["what"] == o["what"])).chain(&new).cloned().collect()
}

/// 바퀴의 시작: 보유 종목을 시세 쪽에 알린다. 반환 = 돌까.
fn hold(eng: &dyn Engine, cx: &Ctx, must: bool) -> bool { cx.hold(eng.guard_targets().into_iter().map(|g| g.inst_id).chain(eng.held().into_iter().map(|h| h.0)), must) }

/// 어떻게 끝나든(오류·패닉) 자리를 내놓는다. 안 그러면 같은 이름으로 계속 재시작하며 하트비트만 새로 써서 둘째 프로그램이 대신 감시를 못 한다.
pub fn run(eng: &mut dyn Engine, cx: &mut Ctx, time: Time, cfg: &Cfg, stop: &AtomicBool, restore: impl FnOnce(&mut dyn Engine, &mut Ctx) -> Res<()>) -> Res<()> {
    let name = eng.name().to_string();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| seat(eng, cx, time, cfg, stop, restore))).unwrap_or_else(|_| Err("panic".into()));
    if r.is_err() { if let Err(e) = cx.ledger().and_then(|l| l.lease_release(&name, &cfg.owner)) { eprintln!("releasing the seat failed (it will expire): {e}") } }
    r
}

/// 끝 = 종료 신호(정상, 리스 반납) · 가상 시계 끝(정상) · 리스 잃음(오류). restore 는 리스를 잡은 뒤에 부른다.
fn seat(eng: &mut dyn Engine, cx: &mut Ctx, mut time: Time, cfg: &Cfg, stop: &AtomicBool, restore: impl FnOnce(&mut dyn Engine, &mut Ctx) -> Res<()>) -> Res<()> {
    let name = eng.name().to_string();
    let old = written(cfg);
    cx.notes = serde_json::from_value(old["notes"].clone()).unwrap_or_default();      // 죽기 직전에 남긴 알림을 재시작이 지우지 않게(봇은 5초마다 읽는다)
    let mut gone = None::<f64>;
    let mut ready = Err("not asked yet".to_string());                           // are quotes visible — in a round that rests because the exchange blocks us, the previous answer stays: saying 'starting' and then not taking the returned seat in the next round would leave it with the second program for 10 minutes
    let mut l = Loop { cfg, late: vec![], unread: false, notes: Default::default(), state: "starting", last_bar: None, errors: 0, fault: None, hb: time.now(), px_bad: None, px_look: f64::NEG_INFINITY, px_told: f64::NEG_INFINITY, px: Default::default(), margin: None, margin_at: f64::NEG_INFINITY, control_at: f64::NEG_INFINITY,
                       why: old["why"].clone(), judged_at: old["judged_at"].as_f64(), judged_s: old["judged_s"].as_f64() };      // 일봉 엔진은 다음 판단이 하루 뒤 — 마지막 판단을 시각과 함께 이어 보인다
    loop {
        if stop.load(Ordering::SeqCst) { return Ok(()) }
        if respec(cfg) { return Err("spec changed — starting again".into()) }
        l.hb = time.now();
        if let Some(c) = &cfg.cover {                                          // 자리를 잡기 전에는 상태 파일에 쓰지 않는다 — 본 프로그램의 '시작 중' 이 돌려 달라는 신호다
            let (now, at) = (l.hb, said(cfg, cfg.status.clone(), l.hb - 30.0));
            let (row, held) = (cx.ledger()?.lease_row(&name)?, cx.ledger()?.open_symbols(&name)?);
            let (own, other) = (row.as_ref().is_some_and(|r| r.0 == cfg.owner), row.as_ref().is_some_and(|r| r.0 != cfg.owner && now - r.2 < cfg.ttl_s));      // 내 줄이 남아 있음 = 대신 감시하다 갑자기 죽었다 → 기다리지 않고 되잡는다
            if other && at.as_deref() == Some("running") { c.back.store(0, Ordering::SeqCst) }
            if other || !cfg.mine { gone = None }
            if other || !cfg.mine || (now - *gone.get_or_insert(now) < c.after_s && !own && !at.is_some_and(|s| BLIND.contains(&s.as_str()))) { time.sleep(1.0); continue }
            ready = cx.sees_before(eng, &held).unwrap_or(ready);
            l.hb = time.now();                                                 // 가격을 묻는 데 30초가 넘기도 한다 — 묻기 전 시각으로 잡으면 잡자마자 만료다
            if let Err(e) = &ready {                    // 나도 아무것도 못 보면 잡지 않는다 — 자리만 쥐면 먼저 보게 된 쪽이 못 잡는다
                if l.state != "waiting for quotes" { eprintln!("{name}: the seat is free but quotes not received: {e}"); l.state = "waiting for quotes" }
                time.sleep(3.0);
                continue;
            }
            if cx.ledger()?.lease_acquire(&name, &cfg.owner, l.hb, cfg.ttl_s)? { break }
            time.sleep(1.0);
            continue;
        }
        if !cfg.mine {                                                        // 설정에서 꺼져 쉬는 엔진(명세의 runtime 이 rust 가 아님) → 자리를 다투지 않고 명세가 바뀌기만 기다린다
            l.state = "resting";
            (l.why, l.judged_at, l.judged_s) = (serde_json::Value::Null, None, None);      // 옛 판단을 매초 새 시각으로 다시 내보내지 않는다
            l.status(eng, cx, l.hb);
            time.sleep(1.0);
            continue;
        }
        let held = cx.ledger()?.open_symbols(&name)?;
        ready = cx.sees_before(eng, &held).unwrap_or(ready);
        l.hb = time.now();
        match &ready {                                                         // 아무 가격도 못 받으면 자리를 잡지 않는다('시작 중' = 둘째 프로그램이 돌려줘도 된다)
            Ok(()) => { l.state = "starting"; if cx.ledger()?.lease_acquire(&name, &cfg.owner, l.hb, cfg.ttl_s)? { break } }
            Err(e) => { if l.state != "waiting for quotes" { eprintln!("{}: waiting for quotes: {e}", eng.name()) } l.state = "waiting for quotes" }
        }
        if cx.ledger()?.lease_row(&name)?.is_some_and(|r| r.0 != cfg.owner && r.1 == "rust" && l.hb - r.2 < cfg.ttl_s) {      // 둘째 프로그램이 쥐고 있다 — 돌려 달라는 말만 따로 남긴다
            if let Some(p) = want(cfg) { put(cfg, &p, &json!({"owner": cfg.owner, "state": l.state, "now": l.hb})) }
        } else { l.status(eng, cx, l.hb) }
        time.sleep(3.0);                                                      // 기다리는 동안 종목마다 가격·호가를 물으니 뜸하게
    }
    if let Some(v) = &mut cx.live { v.lease = Some((name.clone(), cfg.owner.clone())) }
    cx.ledger()?.sit(&name, &cfg.owner);
    let taken = l.hb;                                                         // 지난번에 돌려 달라던 말이 파일에 남아 있다 — 그것으로 방금 잡은 자리를 돌려주지 않는다
    cx.clock.set(time.now());                                                 // 복원 중 알림(기동 대사)의 시각 — 0 이면 봇이 옛 알림으로 보고 안 보낸다
    restore(eng, cx)?;
    l.state = "running";
    if let Some(c) = &cfg.cover {
        let keep = time.now() - (c.back.load(Ordering::SeqCst) as f64) < BACK_S;
        l.state = COVERING;
        let old = written(cfg);                                                // 기다리는 동안 매매 프로그램이 새로 판단했다
        (l.why, l.judged_at, l.judged_s) = (old["why"].clone(), old["judged_at"].as_f64(), old["judged_s"].as_f64());
        l.fault = Some(format!("{COVER_ONLY}{}", if keep { " · the trading program got the seat but could not start" } else { "" }));
        eprintln!("{name}: {}", l.fault.as_deref().unwrap_or(""));
    }
    let bs = eng.bar_seconds();
    if !cfg.fire_on_start { l.last_bar = Some(bar_index(time.now(), bs, cfg.close_delay)) }
    let (mut tick, mut looked, mut pending, mut missing) = (f64::NEG_INFINITY, f64::NEG_INFINITY, None::<(i64, f64)>, None::<(i64, Vec<String>)>);      // missing = 판단한 마감에서 아직 안 온 시리즈
    l.set_block(eng, cx);                                                     // 첫 봉 전에도 막은 이유가 화면에 보이게
    l.status(eng, cx, time.now());
    loop {
        let now = time.now();
        if stop.load(Ordering::SeqCst) || cfg.end.is_some_and(|e| now > e) {      // 판단·체결은 이 루프 안에서 끝까지 돈 뒤라 걸친 주문이 없다
            l.state = "stopped";
            l.status(eng, cx, now);
            cx.ledger()?.lease_release(&name, &cfg.owner)?;
            return Ok(());
        }
        if let Some(e) = cx.broken.take() {                                      // 상태로 먼저 알린다 → 둘째 프로그램이 기다리지 않고 대신 감시
            l.state = "save failed";
            l.fault = Some(e.clone());
            l.status(eng, cx, now);
            return Err(format!("{name}: {e}"));
        }
        if let Some(c) = cfg.cover.as_ref().filter(|c| now - c.back.load(Ordering::SeqCst) as f64 >= BACK_S && !eng.waiting() && !cx.waiting(&name) && said(cfg, want(cfg), taken.max(now - 30.0)).as_deref() == Some("starting")) {      // 본 프로그램이 돌아왔다
            c.back.store(now as u64, Ordering::SeqCst);
            eprintln!("{name}: the trading program is back — returning the seat");
            l.status(eng, cx, now);                                             // 마지막 하트비트 뒤에 생긴 알림
            cx.ledger()?.lease_release(&name, &cfg.owner)?;
            return Ok(());
        }
        if cx.live.as_ref().is_some_and(|v| v.lost.get()) { return Err(format!("{name}: lease lost — decisions stopped")) }
        l.beat(eng, cx, now)?;
        if now - tick >= cfg.tick_s {
            tick = now;                                                       // 밀린 틱은 건너뛴다
            if let Err(e) = l.ticks(eng, cx, &time) {
                if e.contains(HANDOVER) { l.state = "waiting for quotes"; l.status(eng, cx, time.now()) }          // 둘째 프로그램이 기다리지 않고 몇 초 안에 맡는다(BLIND)
                return Err(e);
            }
        }
        let now = time.now();                                                 // 틱이 가격을 기다리는 사이 봉 마감을 넘겼을 수 있다
        if now.rem_euclid(bs as f64) < cfg.close_delay { time.sleep(cfg.poll_s); continue }      // 마감 직후 몇 초: 봉 번호는 아직 앞 봉인데 엔진이 시각으로 찾는 봉은 새 봉이라 '빈 봉'이 된다(이때 막 기동한 경우)
        let cur = bar_index(now, bs, cfg.close_delay);
        if l.last_bar.is_none_or(|b| cur > b) && pending.is_none_or(|(b, _)| cur > b) {
            let close = (cur * bs) as f64;
            pending = Some((cur, (now + 5.0).max(close + crate::store::LATE_WAIT_MS as f64 / 1e3)));      // LiveBars 와 같은 기한
        }
        if let Some((b, until)) = pending {
            let mut told = false;
            let ready = match cx.bars_ready(&eng.series(), (b * bs) as i64 * 1000, now) {
                Ok(x) => x,
                Err(e) => { if now >= until { told = true; cx.tell(format!("{}: could not read a bar file — deciding exits and entries as far as it can be read: {}", eng.name(), e.chars().take(300).collect::<String>())) } false }
            };
            if ready || now >= until {
                let late = if ready { vec![] } else { cx.late(&eng.series(), (b * bs) as i64 * 1000, now) };
                if !late.is_empty() && !told && late != l.late { cx.tell(format!("{}: bar did not arrive by the deadline — will decide exits and entries as it comes: {}", eng.name(), late.join(", "))) }      // 같은 종목이 계속 안 오면 한 번만
                missing = (!late.is_empty()).then(|| (b, late.clone()));
                l.late = late;
                pending = None;
                let first = l.last_bar.replace(b).is_none();                          // 기동 직후 다시 본 지난 봉은 걸린 시간이 아니다(몇 시간으로 찍힌다)
                cx.stale = ((b * bs) as f64) < taken;
                l.bar(eng, cx, &time, (!first).then_some((b * bs) as f64));
                eprintln!("bar decision done {}: {:.1} s after the close", eng.name(), time.now() - (b * bs) as f64);
                l.status(eng, cx, time.now());
            }
        } else if let Some((b, miss)) = missing.take_if(|_| now - looked >= LATE_POLL_S) {      // 기한을 넘긴 봉: 오는 대로 같은 마감의 청산·진입을 판단한다(12-28 사용자)
            looked = now;
            let (close, ser) = (b * bs, eng.series().into_iter().filter(|s| miss.contains(&format!("{} {}", s.id, s.tf))).collect::<Vec<_>>());
            if let Err(e) = cx.bars_ready(&ser, close * 1000, now) { if !l.unread { eprintln!("{}: could not read a late bar file — still looking: {e}", eng.name()) } l.unread = true } else { l.unread = false }      // a series that could not be read stays in `still` below
            let still = cx.late(&ser, close * 1000, now);
            let came: Vec<String> = miss.into_iter().filter(|m| !still.contains(m)).collect();
            if !came.is_empty() {
                cx.clock.set(now);
                cx.tell(format!("{}: judged on a late bar ({:.0}s after the close): {}", eng.name(), now - close as f64, came.join(", ")));
                cx.stale = (close as f64) < taken;
                cx.arrived = Some(came);
                l.bar(eng, cx, &time, Some(close as f64));
                cx.arrived = None;
                l.late = still.clone();
                l.status(eng, cx, time.now());
            }
            missing = (!still.is_empty()).then_some((b, still));
        }
        time.sleep(cfg.poll_s);
    }
}
