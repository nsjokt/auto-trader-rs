//! The four LLM judgement ledgers — record the model's decisions in virtual trades until 2027-03 (M61 coins · M65 shown its holdings · M66 with SNS · M62 US stocks).
//! The rules are fixed by the registration documents (docs/superpowers/specs/2026-12-09-live-judge-engine-design.md · 2026-12-10-live-judge-us-design.md): model, prompt, trading rules and data sources do not change.
//! One cycle: check for a duplicate → (if late, settle only and write missed) → collect → judge → settle open positions (1m path) → enter at the open of the next minute → record. Old code = scripts/live_judge/run.py (archive branch).
pub mod book;
pub mod collect;
pub mod js;
pub mod judge;
pub mod llm;
pub mod social;
pub mod us;
pub mod watch;
pub mod words;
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
/// Start of the cycle that time belongs to = minute 02 of UTC hours 0, 4, 8, …
pub fn cycle_start(us: i64) -> i64 { (us - 2 * MIN_US).div_euclid(240 * MIN_US) * 240 * MIN_US + 2 * MIN_US }

/// The outside world. Tests and recalculations put in saved answers.
pub struct World<'a> {
    pub clock: &'a dyn Fn() -> i64, pub sleep: &'a dyn Fn(f64),
    pub who: Option<(i64, String)>,      // the process that ran (its number, first 8 characters of the hash of the machine's name). None = the form of records before 12-18 (recalculation)
    pub collect: &'a dyn Fn(i64) -> Res<J>, pub judge: &'a dyn Fn(&J, Option<&J>) -> Res<J>,
    pub bars: &'a dyn Fn(&str, i64, i64) -> Res<Vec<Bar>>, pub funding: &'a dyn Fn(&str, i64, i64) -> Res<f64>,
}

/// The present state of a ledger (state.json). Its other fields are carried along as written.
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

/// Unlocks when let go — by closing the file alone, a child just split off would hold the same lock a little longer.
pub struct Lock(std::fs::File);
impl Drop for Lock { fn drop(&mut self) { self.0.unlock().ok(); } }      // if this fails, closing the file unlocks it
/// One run's place: takes the folder's lock and finishes what the run before left half written. None = another run is going on.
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

/// The record of an exit. ret and cost follow the caller's rules (coins = fee and slippage, US = stock costs).
pub fn exit_record(p: &Pos, x: &Out, cycle: &str, funding: &dyn Fn(&str, i64, i64) -> Res<f64>) -> J {
    let (rate, missing) = match funding(&p.coin, p.entry_ms, x.ms) { Ok(r) => (r, false), Err(_) => (0.0, true) };      // funding that did not come is 0 with a mark — the exit is recorded
    let (paid, cost, gross) = (NOTIONAL * p.dir as f64 * rate, NOTIONAL * (FEE + SLIP) * 2.0, p.gross(x.px));
    exit_row(p, x, cycle, "hold_h", (x.ms - p.entry_ms) as f64 / 3_600_000.0).merge(obj! {"ret_gross" => gross / NOTIONAL, "cost_usd" => cost, "funding_usd" => paid, "funding_missing" => missing,
        "pnl_usd" => gross - cost - paid, "flip_pnl_usd" => -gross - cost + paid})      // flip = had the same trade been taken the other way
}
pub fn exit_row(p: &Pos, x: &Out, cycle: &str, held: &str, n: f64) -> J {
    obj! {"type" => "exit", "cycle" => cycle, "trade_id" => p.trade_id.as_str(), "coin" => p.coin.as_str(), "direction" => p.dir, "mode" => p.mode.as_str(), "confidence" => p.confidence,
        "entry_ms" => p.entry_ms, "entry_px" => p.entry_px, "exit_ms" => x.ms, "exit_px" => x.px, "reason" => x.why, "gap_minutes" => x.gaps, held => n}
}

type Prices = Vec<(String, f64)>;
pub fn price(px: &Prices, c: &str) -> Option<f64> { px.iter().rev().find(|x| x.0 == c).map(|x| x.1) }

/// Settles open positions up to the last 1m bar ended before `until`. A coin whose bars did not come stays as it is, and its decision of this cycle counts as failed. → (last values, coins that did not come)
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
/// Writes one cycle at once: snapshot → events (exits and entries only once, by trade number) → valuation → state → judgement line. With the judgement line there, the cycle is finished.
pub fn commit(root: &Path, st: &mut State, cycle: &str, records: Vec<J>, mark: &Prices, judgment: J, snapshot: Option<J>) -> Res<()> {
    let (ev, seen): (_, Vec<_>) = ("events.jsonl", book::lines(&root.join("events.jsonl"))?.iter().map(trade_key).collect());
    let mut t = Txn::default();
    if let Some(s) = snapshot { t.add(root, "snapshots.jsonl", obj! {"cycle" => cycle, "snapshot" => s})? }
    for r in records {
        let k = trade_key(&r);
        if k.0 == "exit" { for x in ["realized_usd", "flip_realized_usd"] { st.add(x, r.num(if x == "realized_usd" { "pnl_usd" } else { "flip_pnl_usd" })?)? } }      // added before dropping duplicates: the state does not yet hold the profit of an old run that wrote its events and died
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

/// What the ledger that shows its holdings (M65) tells the model. The exit line now in force follows the same rules as the settling.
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

/// Turns every decision into a failure.
pub fn void(j: J, why: &str) -> J {
    let all = |x: J| J::Obj(j.get("decisions").map(J::obj).unwrap_or_default().iter().map(|d| (d.0.clone(), x.clone())).collect());
    let (a, b) = (all(J::Null), all(why.into()));
    j.with("decisions", a).with("failures", b)
}
pub fn status(dec: &J) -> &'static str { match (dec.obj().iter().filter(|d| d.1 == J::Null).count(), dec.obj().len()) { (0, _) => "ok", (a, b) if a == b => "failed", _ => "partial" } }

/// Are the 1m bars there up to the last ended minute? A 200 with an empty list, or an answer cut short, is not read as 'the stop was not hit' (12-27 review 8).
fn whole(l: Vec<Bar>, a: i64, b: i64) -> Res<Vec<Bar>> {
    let (want, got) = ((b.div_euclid(M) - 1) * M, l.last().map(|x| x.0));
    if want >= a && got.is_none_or(|t| t < want) { return Err(format!("1분봉이 {} 까지 와야 하는데 {}", iso_utc(want * 1000), got.map_or("하나도 안 옴".into(), |t| format!("{} 까지만 옴", iso_utc(t * 1000))))) }
    Ok(l)
}
/// One cycle of a coin ledger. show = the model sees the holdings (M65).
pub fn run_cycle(now: i64, root: &Path, w: &World, show: bool) -> Res<J> {
    let Some(_lock) = enter(root)? else { return Ok(obj! {"status" => "locked"}) };
    let start = cycle_start(now);
    let cycle = iso_utc(start);
    if done(root, &cycle)? { return Ok(said("duplicate", &cycle)) }
    let bars = |c: &str, a: i64, b: i64| (0..3).find_map(|i| match (w.bars)(c, a, b).and_then(|l| whole(l, a, b)) { Err(_) if i < 2 => { (w.sleep)(2.0); None } r => Some(r) }).unwrap();      // one failed fetch of minute bars does not throw the cycle away
    let w = &World { bars: &bars, who: w.who.clone(), ..*w };
    let (mut st, mut recs) = (State::load(root)?, vec![]);
    let proc = w.who.as_ref().map_or(obj! {}, |(pid, host)| obj! {"started_at" => iso_utc((w.clock)()), "pid" => *pid, "host" => host.as_str()});
    let head = obj! {"cycle" => cycle.as_str(), "at" => iso_utc(now)};
    if now - start > LATE {
        let (px, _) = settle_all(&mut st, ms(now), w, &cycle, &mut recs)?;
        commit(root, &mut st, &cycle, recs, &px, head.with("status", "missed").merge(proc), None)?;
        return Ok(said("missed", &cycle));
    }
    if w.who.is_some() {      // a trace that it tried, before the model is called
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
    let t = ms(judged.div_euclid(MIN_US) * MIN_US) + M;      // enters at the open of the minute after the judgement ended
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
/// Why a cycle has not one usable decision — the command ends as failed and the job runner alerts.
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
    sha256(b.split(|x| *x == 0).next().unwrap_or(&[]))[..8].into()      // of the machine's name only a hash is kept
}
/// 0 before 1970 — the cycle is then in 1970 and written as missed.
fn clock() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as i64) }
fn nap(s: f64) { std::thread::sleep(std::time::Duration::from_secs_f64(s)) }

/// The command `at-jobs ledger coin|pos|sns|us|files` — one cycle of one ledger (files = all instruction files switched on).
pub fn main(which: &str, data: &Path) -> Res<J> {
    let get: Fetch = &collect::http_get;
    let run = |p: &str, schema: &J| llm::run("claude", p, judge::MODEL, schema);
    let coin = |us| collect::collect(us, get, &clock);
    let sns = |us| social::attach(coin(us)?, us, get, &nap, clock(), &data.join("live_judge_sns/raw"));
    let w = World { clock: &clock, sleep: &nap, who: Some((std::process::id() as i64, host())), collect: if which == "sns" { &sns } else { &coin }, judge: &|s, p| judge::coins(s, p, &run),
        bars: &|c, a, b| collect::minute_bars(get, c, a, b), funding: &|c, a, b| collect::funding_sum(get, c, a, b) };
    match which {
        "files" => words::main(data, &clock, &nap, (std::process::id() as i64, host())),
        "coin" => run_cycle(clock(), &data.join("live_judge"), &w, false),
        "pos" => run_cycle(clock(), &data.join("live_judge_pos"), &w, true),
        "sns" => run_cycle(clock(), &data.join("live_judge_sns"), &w, false),
        "us" => us::run_session(clock(), &data.join("live_judge_us"), &us::World { clock: &clock, collect: &|d| us::collect(d, get), judge: &|s| us::judge_us(s, &run), bars: &|s, a, b| us::daily_bars(get, s, a, b) }),
        x => Err(format!("unknown ledger {x} — coin|pos|sns|us|files")),
    }
}
