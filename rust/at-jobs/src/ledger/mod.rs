//! LLM 판단 장부 넷 — 가상 매매로 모델의 판단을 2027-03 까지 기록한다(M61 코인 · M65 보유를 보여 줌 · M66 SNS 더함 · M62 미국 주식).
//! 규칙은 등록 문서로 고정돼 있다(docs/superpowers/specs/2026-12-09-live-judge-engine-design.md · 2026-12-10-live-judge-us-design.md): 모델·프롬프트·거래 규칙·자료 원천을 바꾸지 않는다.
//! 한 주기: 중복 확인 → (늦으면 정산만 하고 missed) → 수집 → 판단 → 열린 포지션 정산(1분 경로) → 다음 분 시가 진입 → 기록. 옛 코드 = scripts/live_judge/run.py(보관 가지).
pub mod book;
pub mod collect;
pub mod js;
pub mod judge;
pub mod llm;
pub mod social;
pub mod us;
pub mod watch;
pub mod xml;

use crate::{obj, Res};
use at_runtime::replay::iso_utc;
pub(crate) use at_data::sha::sha256;
use book::{apply, settle, template, Bar, Book, Event, Out, Pos, Txn, FEE, M, NOTIONAL, SLIP};
use collect::{Fetch, COINS};
use js::{round, J};
use std::path::Path;

const MIN_US: i64 = 60_000_000;
pub const JUDGE_MAX: i64 = 15 * MIN_US;
const LATE: i64 = 60 * MIN_US;

/// int(datetime.timestamp() * 1000)
pub fn ms(us: i64) -> i64 { (us as f64 / 1e6 * 1000.0) as i64 }
/// 그 시각이 속한 주기의 시작 = UTC 0·4·8·…시 02분.
pub fn cycle_start(us: i64) -> i64 { (us - 2 * MIN_US).div_euclid(240 * MIN_US) * 240 * MIN_US + 2 * MIN_US }

/// 바깥 세상. 시험과 재계산은 저장된 것을 넣는다.
pub struct World<'a> {
    pub clock: &'a dyn Fn() -> i64, pub sleep: &'a dyn Fn(f64),
    pub who: Option<(i64, String)>,      // 돈 프로세스(번호, 기계 이름의 해시 8자). None = 12-18 전 기록의 모양(재계산)
    pub collect: &'a dyn Fn(i64) -> Res<J>, pub judge: &'a dyn Fn(&J, Option<&J>) -> Res<J>,
    pub bars: &'a dyn Fn(&str, i64, i64) -> Res<Vec<Bar>>, pub funding: &'a dyn Fn(&str, i64, i64) -> Res<f64>,
}

/// 장부의 지금 상태(state.json). 나머지 칸은 적힌 그대로 들고 다닌다.
pub struct State { pub book: Book, pub rest: J }
impl State {
    pub fn load(root: &Path) -> Res<State> {
        let p = root.join("state.json");
        let rest = match std::fs::read_to_string(&p) {
            Ok(t) => js::parse(&t).map_err(|e| format!("{}: {e}", p.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => obj! {"positions" => obj! {}, "realized_usd" => 0.0, "flip_realized_usd" => 0.0},
            Err(e) => return Err(format!("{}: {e}", p.display())),
        };
        let book = rest.get("positions").ok_or("state.json: no positions")?.obj().iter().map(|(c, p)| Ok((c.clone(), Pos::read(p)?))).collect::<Res<Book>>()?;
        Ok(State { book, rest })
    }
    fn j(&self) -> J { self.rest.clone().with("positions", J::Obj(self.book.iter().map(|(c, p)| (c.clone(), p.j())).collect())) }
    fn add(&mut self, k: &str, x: f64) -> Res<()> { let v = self.rest.num(k)? + x; self.rest.set(k, v); Ok(()) }
}

/// 손을 놓을 때 잠금을 푼다 — 파일을 닫기만 하면, 막 갈라져 나온 자식이 같은 잠금을 잠깐 더 쥐고 있다.
pub struct Lock(std::fs::File);
impl Drop for Lock { fn drop(&mut self) { self.0.unlock().ok(); } }      // 못 풀어도 파일이 닫히며 풀린다
/// 한 실행의 자리: 폴더 잠금을 쥐고, 앞 실행이 쓰다 만 것을 끝낸다. None = 다른 실행이 도는 중.
pub fn enter(root: &Path) -> Res<Option<Lock>> {
    let e = |x: std::io::Error| format!("{}: {x}", root.display());
    std::fs::create_dir_all(root).map_err(e)?;
    let f = std::fs::File::create(root.join(".lock")).map_err(e)?;
    match f.try_lock() { Ok(()) => {} Err(std::fs::TryLockError::WouldBlock) => return Ok(None), Err(std::fs::TryLockError::Error(x)) => return Err(e(x)) }
    let f = Lock(f);
    book::finish(root)?;
    Ok(Some(f))
}
pub fn done(root: &Path, cycle: &str) -> Res<bool> { Ok(book::lines(&root.join("judgments.jsonl"))?.iter().any(|r| r.get("cycle").and_then(J::s) == Some(cycle))) }
pub fn said(status: &str, cycle: &str) -> J { obj! {"status" => status, "cycle" => cycle} }

/// 청산 기록. ret·cost 는 부르는 쪽 규칙(코인 = 수수료·슬리피지, 미국 = 주식 비용).
pub fn exit_record(p: &Pos, x: &Out, cycle: &str, funding: &dyn Fn(&str, i64, i64) -> Res<f64>) -> J {
    let (rate, missing) = match funding(&p.coin, p.entry_ms, x.ms) { Ok(r) => (r, false), Err(_) => (0.0, true) };      // 못 받은 펀딩은 0 으로 두고 표시 — 청산은 기록한다
    let (paid, cost, gross) = (NOTIONAL * p.dir as f64 * rate, NOTIONAL * (FEE + SLIP) * 2.0, p.gross(x.px));
    exit_row(p, x, cycle, "hold_h", (x.ms - p.entry_ms) as f64 / 3_600_000.0).merge(obj! {"ret_gross" => gross / NOTIONAL, "cost_usd" => cost, "funding_usd" => paid, "funding_missing" => missing,
        "pnl_usd" => gross - cost - paid, "flip_pnl_usd" => -gross - cost + paid})      // flip = 같은 거래를 반대로 했을 때
}
pub fn exit_row(p: &Pos, x: &Out, cycle: &str, held: &str, n: f64) -> J {
    obj! {"type" => "exit", "cycle" => cycle, "trade_id" => p.trade_id.as_str(), "coin" => p.coin.as_str(), "direction" => p.dir, "mode" => p.mode.as_str(), "confidence" => p.confidence,
        "entry_ms" => p.entry_ms, "entry_px" => p.entry_px, "exit_ms" => x.ms, "exit_px" => x.px, "reason" => x.why, "gap_minutes" => x.gaps, held => n}
}

type Prices = Vec<(String, f64)>;
pub fn price(px: &Prices, c: &str) -> Option<f64> { px.iter().rev().find(|x| x.0 == c).map(|x| x.1) }

/// 열린 포지션을 until 전에 끝난 1분봉까지 정산한다. 봉을 못 받은 코인은 그대로 두고 그 주기 판단도 실패로 친다. → (마지막 값, 못 받은 코인)
fn settle_all(st: &mut State, until: i64, w: &World, cycle: &str, out: &mut Vec<J>) -> Res<(Prices, Vec<String>)> {
    let (mut px, mut failed) = (vec![], vec![]);
    for (c, p) in st.book.clone() {
        let bars = match (w.bars)(&c, p.entry_ms, until) {
            Ok(b) => b,
            Err(e) => { out.push(obj! {"type" => "settle_failed", "cycle" => cycle, "coin" => c.as_str(), "error" => collect::cut(&e, 200)}); failed.push(c); continue }
        };
        if let Some(b) = bars.last() { px.push((c.clone(), b.1[3])) }
        let at = st.book.iter().position(|x| x.0 == c).unwrap();
        match settle(&p, &bars, until)? {
            Ok(q) => st.book[at].1 = q,
            Err(x) => { out.push(exit_record(&p, &x, cycle, w.funding)); st.book.remove(at); }
        }
    }
    Ok((px, failed))
}

fn trade_key(r: &J) -> (String, Option<String>) { (r.get("type").and_then(J::s).unwrap_or("").into(), r.get("trade_id").or_else(|| r.get("position")?.get("trade_id")).and_then(J::s).map(String::from)) }
/// 한 주기의 기록을 한 번에: 스냅샷 → 사건(청산·진입은 거래 번호로 한 번만) → 평가 → 상태 → 판단 줄. 판단 줄이 있으면 그 주기는 끝난 것이다.
pub fn commit(root: &Path, st: &mut State, cycle: &str, records: Vec<J>, mark: &Prices, judgment: J, snapshot: Option<J>) -> Res<()> {
    let (ev, seen): (_, Vec<_>) = ("events.jsonl", book::lines(&root.join("events.jsonl"))?.iter().map(trade_key).collect());
    let mut t = Txn::default();
    if let Some(s) = snapshot { t.add(root, "snapshots.jsonl", obj! {"cycle" => cycle, "snapshot" => s})? }
    for r in records {
        let k = trade_key(&r);
        if k.0 == "exit" { for x in ["realized_usd", "flip_realized_usd"] { st.add(x, r.num(if x == "realized_usd" { "pnl_usd" } else { "flip_pnl_usd" })?)? } }      // 중복을 거르기 전에 더한다: 사건만 적고 죽은 옛 실행의 손익은 상태에 아직 없다
        if ["exit", "entry"].contains(&k.0.as_str()) && seen.contains(&k) { continue }
        t.add(root, ev, r)?;
    }
    let un = st.book.iter().map(|(c, p)| (c.clone(), J::from(price(mark, c).filter(|x| *x != 0.0).map(|x| p.gross(x))))).collect();
    let real = |k: &str| st.rest.get(k).cloned().unwrap_or(J::Null);
    t.add(root, ev, obj! {"type" => "mark", "cycle" => cycle, "unrealized_usd" => J::Obj(un), "realized_usd" => real("realized_usd"), "flip_realized_usd" => real("flip_realized_usd")})?;
    t.state(&st.j());
    t.add(root, "judgments.jsonl", judgment)?;
    t.commit(root)
}

/// 보유를 보여 주는 장부(M65)가 모델에게 주는 정보. 지금 걸린 청산선은 정산과 같은 규칙으로 낸다.
fn position_info(st: &State, px: &Prices, now: i64, unchecked: &[String]) -> Res<J> {
    st.book.iter().map(|(c, p)| {
        let (t, d, e) = (template(&p.mode)?, p.dir as f64, p.entry_px);
        let last = price(px, c).filter(|x| *x != 0.0);
        let armed = t.trail.is_some_and(|(arm, _)| d * (p.peak_px - e) / e >= arm);
        let stop = e * (1.0 - d * t.stop);
        let eff = t.trail.map(|(_, tr)| p.peak_px * (1.0 - d * tr)).filter(|x| armed && d * (x - stop) > 0.0).unwrap_or(stop);
        let held = (now - p.entry_ms) as f64 / 3_600_000.0;
        Ok((c.clone(), obj! {"direction" => if d > 0.0 { "long" } else { "short" }, "mode" => p.mode.as_str(), "entry_time" => iso_utc(p.entry_ms * 1000), "entry_px" => e, "hours_held" => round(held, 2),
            "unrealized_pct" => last.map(|x| round(100.0 * d * (x - e) / e, 2)), "stop_px" => round(stop, 6), "take_profit_px" => t.tp.map(|x| round(e * (1.0 + d * x), 6)),
            "trailing" => t.trail.map(|(arm, tr)| format!("{:.0}% trail after +{:.0}%", tr * 100.0, arm * 100.0)), "trail_armed" => armed, "peak_px" => p.peak_px, "effective_stop_px" => round(eff, 6),
            "time_limit_h" => t.cap, "hours_left" => round(t.cap as f64 - held, 2), "checked" => !unchecked.contains(c)}))
    }).collect::<Res<_>>().map(J::Obj)
}

/// 판단을 모두 실패로.
pub fn void(j: J, why: &str) -> J {
    let all = |x: J| J::Obj(j.get("decisions").map(J::obj).unwrap_or_default().iter().map(|d| (d.0.clone(), x.clone())).collect());
    let (a, b) = (all(J::Null), all(why.into()));
    j.with("decisions", a).with("failures", b)
}
pub fn status(dec: &J) -> &'static str { match (dec.obj().iter().filter(|d| d.1 == J::Null).count(), dec.obj().len()) { (0, _) => "ok", (a, b) if a == b => "failed", _ => "partial" } }

/// 끝난 분까지 다 온 1분봉인가. 200 + 빈 목록이나 뒤가 잘린 답을 '손절에 안 걸림'으로 읽지 않는다(12-27 검수 8).
fn whole(l: Vec<Bar>, a: i64, b: i64) -> Res<Vec<Bar>> {
    let (want, got) = ((b.div_euclid(M) - 1) * M, l.last().map(|x| x.0));
    if want >= a && got.is_none_or(|t| t < want) { return Err(format!("1분봉이 {} 까지 와야 하는데 {}", iso_utc(want * 1000), got.map_or("하나도 안 옴".into(), |t| format!("{} 까지만 옴", iso_utc(t * 1000))))) }
    Ok(l)
}
/// 코인 장부 한 주기. show = 보유를 모델에게 보여 준다(M65).
pub fn run_cycle(now: i64, root: &Path, w: &World, show: bool) -> Res<J> {
    let Some(_lock) = enter(root)? else { return Ok(obj! {"status" => "locked"}) };
    let start = cycle_start(now);
    let cycle = iso_utc(start);
    if done(root, &cycle)? { return Ok(said("duplicate", &cycle)) }
    let bars = |c: &str, a: i64, b: i64| (0..3).find_map(|i| match (w.bars)(c, a, b).and_then(|l| whole(l, a, b)) { Err(_) if i < 2 => { (w.sleep)(2.0); None } r => Some(r) }).unwrap();      // 분봉 한 번 실패로 주기를 버리지 않는다
    let w = &World { bars: &bars, who: w.who.clone(), ..*w };
    let (mut st, mut recs) = (State::load(root)?, vec![]);
    let proc = w.who.as_ref().map_or(obj! {}, |(pid, host)| obj! {"started_at" => iso_utc((w.clock)()), "pid" => *pid, "host" => host.as_str()});
    let head = obj! {"cycle" => cycle.as_str(), "at" => iso_utc(now)};
    if now - start > LATE {
        let (px, _) = settle_all(&mut st, ms(now), w, &cycle, &mut recs)?;
        commit(root, &mut st, &cycle, recs, &px, head.with("status", "missed").merge(proc), None)?;
        return Ok(said("missed", &cycle));
    }
    if w.who.is_some() {      // 모델을 부르기 전에 시도한 흔적
        let mut t = Txn::default();
        t.add(root, "attempts.jsonl", head.clone().merge(proc.clone()))?;
        t.commit(root)?;
    }
    let (snap, mut j);
    if show {
        let at = ms(now.div_euclid(MIN_US) * MIN_US);
        let (px, failed) = settle_all(&mut st, at, w, &cycle, &mut recs)?;
        let info = position_info(&st, &px, at, &failed)?;
        snap = (w.collect)(now)?;
        let mut failed: Vec<&str> = failed.iter().map(String::as_str).collect();
        failed.sort_unstable();
        j = (w.judge)(&snap, Some(&info))?.with("positions_shown", info.clone()).with("pre_settle_failed", failed);
    } else {
        snap = (w.collect)(now)?;
        j = (w.judge)(&snap, None)?;
    }
    let judged = (w.clock)();
    if judged - now > JUDGE_MAX { j = void(j, "timeout") }
    let t = ms(judged.div_euclid(MIN_US) * MIN_US) + M;      // 판단이 끝난 다음 분의 시가에 들어간다
    (w.sleep)(((t - ms((w.clock)())) as f64 / 1000.0 + 5.0).max(0.0));
    let (mut px, failed) = settle_all(&mut st, t, w, &cycle, &mut recs)?;
    let all = j.get("decisions").cloned().ok_or("shape of the decisions")?;
    let (mut fresh, mut missing) = (vec![], vec![]);
    for c in COINS {
        let open = (0..3).find_map(|i| match (w.bars)(c, t, t + M).ok().and_then(|b| b.first().filter(|b| b.0 == t).map(|b| b.1[0])) { None if i < 2 => { (w.sleep)(2.0); None } r => Some(r) }).flatten();
        match open { Some(x) => fresh.push((c.to_string(), x)), None if all.some(c).is_some() => missing.push(c), None => {} }
    }
    let dec = J::Obj(all.obj().iter().map(|(c, d)| (c.clone(), if price(&fresh, c).is_some() && !failed.contains(c) { d.clone() } else { J::Null })).collect());
    for e in apply(&mut st.book, &dec, &|c| price(&fresh, c), t)? {
        recs.push(match e { Event::Close(p, x) => exit_record(&p, &x, &cycle, w.funding), Event::Note(n) => n.with("cycle", cycle.as_str()) });
    }
    px.extend(fresh);
    let mut failed: Vec<&str> = failed.iter().map(String::as_str).collect();
    failed.sort_unstable();
    let s = status(&dec);
    let why = failed_why(s, &j, &missing, &failed);
    let row = head.merge(proc).with("decided_at", iso_utc(judged)).with("status", s).with("entry_failed", missing).with("settle_failed", failed).merge(j);
    commit(root, &mut st, &cycle, recs, &px, row, Some(snap))?;
    Ok(match why { Some(e) => said(s, &cycle).with("error", e), None => said(s, &cycle) })
}
/// 쓸 수 있는 판단이 하나도 없는 회차의 까닭 — 명령이 실패로 끝나 예약 실행기가 알린다.
pub fn failed_why(status: &str, j: &J, no_entry: &[&str], unsettled: &[&str]) -> Option<String> {
    if status != "failed" { return None }
    let mut l = vec![];
    if !no_entry.is_empty() { l.push(format!("entry open price not received: {}", no_entry.join(", "))) }
    if !unsettled.is_empty() { l.push(format!("1-minute bars of the holdings not received: {}", unsettled.join(", "))) }
    if let Some(e) = j.some("error").and_then(J::s) { l.push(e.into()) } else if let Some(f) = j.some("failures").filter(|f| !f.obj().is_empty()) { l.push(f.dumps()) }
    Some(collect::cut(&l.join(" · "), 300))
}

extern "C" { fn gethostname(name: *mut u8, len: usize) -> i32; }
fn host() -> String {
    let mut b = [0u8; 256];
    unsafe { gethostname(b.as_mut_ptr(), 255) };
    sha256(b.split(|x| *x == 0).next().unwrap_or(&[]))[..8].into()      // 기계 이름은 해시만 남긴다
}
/// 1970 년 앞이면 0 — 그러면 주기가 1970 년이 되어 missed 로 적힌다.
fn clock() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as i64) }
fn nap(s: f64) { std::thread::sleep(std::time::Duration::from_secs_f64(s)) }

/// 명령 `at-jobs ledger coin|pos|sns|us` — 장부 하나의 한 주기.
pub fn main(which: &str, data: &Path) -> Res<J> {
    let get: Fetch = &collect::http_get;
    let run = |p: &str, schema: &J| llm::run("claude", p, judge::MODEL, schema);
    let coin = |us| collect::collect(us, get, &clock);
    let sns = |us| social::attach(coin(us)?, us, get, &nap, clock(), &data.join("live_judge_sns/raw"));
    let w = World { clock: &clock, sleep: &nap, who: Some((std::process::id() as i64, host())), collect: if which == "sns" { &sns } else { &coin }, judge: &|s, p| judge::coins(s, p, &run),
        bars: &|c, a, b| collect::minute_bars(get, c, a, b), funding: &|c, a, b| collect::funding_sum(get, c, a, b) };
    match which {
        "coin" => run_cycle(clock(), &data.join("live_judge"), &w, false),
        "pos" => run_cycle(clock(), &data.join("live_judge_pos"), &w, true),
        "sns" => run_cycle(clock(), &data.join("live_judge_sns"), &w, false),
        "us" => us::run_session(clock(), &data.join("live_judge_us"), &us::World { clock: &clock, collect: &|d| us::collect(d, get), judge: &|s| us::judge_us(s, &run), bars: &|s, a, b| us::daily_bars(get, s, a, b) }),
        x => Err(format!("unknown ledger {x} — coin|pos|sns|us")),
    }
}
