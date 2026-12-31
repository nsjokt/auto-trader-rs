//! The loop that runs all the time (M89 P2a 7-2) — runs one engine live. Its rules = docs/2026-12-22-rust-library-review-2.md, the section with the rules for 7-2.
//!   Take the lease → restore from the ledger → decide at bar closes, watch ticks. Order = stop and lease > watch over exits > bar decision.
//!   Bars and ticks that piled up are not worked off (once, the latest). Losing the lease ends it with an error (the restart restores anew).
//! The clock can be changed: Wall = the real one, Sim = sleeping moves virtual time on (to compare this same loop with the replay).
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
    pub tick_s: f64,              // how often ticks are watched (tick_interval_sec)
    pub hb_s: f64,                // heartbeat of the lease
    pub ttl_s: f64,               // when the lease expires (core/engine_lease.TTL_S)
    pub poll_s: f64,
    pub mine: bool,               // the spec's runtime is rust (or missing = a test)
    pub px_fail_s: f64,           // told when the price of something held (for a close the order book too) has been missing this long. When no symbol at all can be seen, give up the seat and end → the second program takes it
    pub hold: Option<String>,     // `hold` in the spec: ledger and wallet do not agree → only new entries are blocked, exits go on. The old Python bot wrote it; the check at start is now Ctx::mismatch
    pub window: (Option<f64>, Option<f64>),   // the strategy's period (epoch seconds, start included, end not) — outside it only new entries are blocked
    pub spec: Option<(PathBuf, String)>,   // the spec as read. When the file changes, end (the restart takes the new settings)
    pub fire_on_start: bool,      // judge the latest bar once right after a start
    pub status: Option<PathBuf>,
    pub end: Option<f64>,         // virtual clock only
    pub cover: Option<Cover>,     // if set, this is the second program: it only closes, while the seat of the main program is empty (M102.1 ①)
}

/// The second program. back = when it last returned the seat (epoch seconds, 0 = never, or the main one was seen running since).
#[derive(Clone)]
pub struct Cover { pub after_s: f64, pub back: Arc<AtomicU64> }
/// If the seat was returned and falls empty again before the main program got to running, it is kept this long — handing it back and forth leaves a gap in the watch each time.
const BACK_S: f64 = 600.0;
pub const COVERING: &str = "covering";
/// The main program itself says that it cannot watch — no reason to wait after_s for the empty seat.
const BLIND: [&str; 2] = ["waiting for quotes", "save failed"];
/// When the market data service has been away this long, new entries are blocked (prices fetched directly serve stops and exits only).
const MD_DOWN_S: f64 = 60.0;
const LATE_POLL_S: f64 = 5.0;            // how often to look for a late bar — each look reads the file anew (12 ms each)

/// Why an engine switched off in the config (spec window ends at 0) may not enter — nor does it start work that prepares the next entry, such as rebalancing.
pub const CLOSED: &str = "switched off in the config — exits only";
const COVER_ONLY: &str = "the trading program is stopped — the second program covers exits only (no new entries)";
const MD_DOWN: &str = "market data service down — exits only";
/// Is this a time only for exits and finishing up? Not so when the user stopped the engine or outside its period (those block entries only, rebalancing goes on).
pub fn wind_down(block: Option<&str>) -> bool { matches!(block, Some(CLOSED | COVER_ONLY | MD_DOWN)) }
/// A run that ends with these words does not take the seat back at once (at-bot rests 90 seconds).
pub const HANDOVER: &str = "handing the watch over to the second program";

pub static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn on_signal(_: i32) { STOP.store(true, Ordering::SeqCst) }
extern "C" { fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize; }

/// SIGTERM (15) and SIGINT (2) → STOP. The handler writes one atomic and nothing else (signal safe).
pub fn catch_signals() { unsafe { signal(15, on_signal); signal(2, on_signal); } }

/// When it cannot be read it counts as unchanged — go on with the spec already read (the watch over holdings does not stop).
fn respec(cfg: &Cfg) -> bool { cfg.spec.as_ref().is_some_and(|(p, old)| match std::fs::read_to_string(p) { Ok(s) => s != *old, Err(e) => { eprintln!("could not read the spec again {}: {e}", p.display()); false } }) }

/// What the status file holds now (missing = null; broken = logged and null — it is a file for the screens, so it does not block trading).
fn written(cfg: &Cfg) -> serde_json::Value {
    let Some(p) = &cfg.status else { return serde_json::Value::Null };
    match std::fs::read_to_string(p).map_err(|e| (e.kind() == std::io::ErrorKind::NotFound, e.to_string())).and_then(|s| serde_json::from_str(&s).map_err(|e| (false, e.to_string()))) {
        Ok(v) => v,
        Err((none, e)) => { if !none { eprintln!("could not read the status file (kept alerts and the last decision are not carried over) {}: {e}", p.display()) } serde_json::Value::Null }
    }
}
/// Where the waiting one writes its state while another trading program has the seat — only the holder of the seat writes the status file (with two taking turns, errors would come and go on the screens).
fn want(cfg: &Cfg) -> Option<PathBuf> { cfg.status.as_ref().map(|p| p.with_extension("want.json")) }
fn put(cfg: &Cfg, p: &std::path::Path, v: &serde_json::Value) {
    let tmp = p.with_extension(format!("{}.tmp", cfg.owner));                  // so that two programs do not use the same temporary file
    if let Err(e) = std::fs::write(&tmp, format!("{v}\n")).and_then(|_| std::fs::rename(&tmp, p)) { eprintln!("state file: {e}") }
}
/// State the main program wrote later than `after` (nothing if I wrote it). Missing or broken = it said nothing — whether the seat is taken is judged by the heartbeat in the ledger.
fn said(cfg: &Cfg, p: Option<PathBuf>, after: f64) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p?).ok()?).ok()?;
    (v["owner"] != cfg.owner.as_str() && v["now"].as_f64()? > after).then(|| v["state"].as_str().map(String::from))?
}

struct Loop<'a> { cfg: &'a Cfg, late: Vec<String>, unread: bool, notes: std::cell::RefCell<Vec<(f64, String)>>, state: &'static str, last_bar: Option<i64>, errors: usize, fault: Option<String>, hb: f64, px_bad: Option<f64>, px_look: f64, px_told: f64, px: serde_json::Map<String, serde_json::Value>, margin: Option<serde_json::Value>, margin_at: f64, control_at: f64,
                  why: serde_json::Value, judged_at: Option<f64>, judged_s: Option<f64> }      // the last decision: the conditions seen, when it ended, seconds since the bar close (none for engines that judge on every tick)

impl Loop<'_> {
    fn status(&self, eng: &dyn Engine, cx: &Ctx, now: f64) {
        let Some(p) = &self.cfg.status else { return };
        let (prev, mut notes) = (written(self.cfg), self.notes.borrow_mut());
        if prev["owner"] != self.cfg.owner.as_str() { notes.extend(serde_json::from_value::<Vec<(f64, String)>>(prev["notes"].clone()).unwrap_or_default()) }      // do not wipe out alerts left by another program (none = a status without the alerts field)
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

    /// An error of ledger or spec = money and records may not agree → block new entries (until a restart), go on watching exits.
    fn failed(&mut self, what: &str, e: String) {
        self.errors += 1;
        eprintln!("error {what}: {e} — new entries blocked until a restart");
        self.fault.get_or_insert(format!("{what}: {e}"));
    }

    /// Heartbeat of the lease (every hb_s) + has the spec changed. An error = seat lost, or start again. (Timed apart, the heartbeat of the ticks would always push the time ahead and the spec would never be looked at.)
    fn beat(&mut self, eng: &dyn Engine, cx: &Ctx, now: f64) -> Res<()> {
        if now - self.hb < self.cfg.hb_s { return Ok(()) }
        if !cx.ledger()?.lease_renew(eng.name(), &self.cfg.owner, now)? { return Err(format!("{}: lease lost — decisions stopped", eng.name())) }
        if respec(self.cfg) { return Err("spec changed — starting again".into()) }
        self.hb = now;
        if eng.open_ids().is_empty() { cx.md_pulse() }                         // with something held, the price requests show it — waiting here as well would let the seat expire in the middle of a stop
        self.status(eng, cx, now);
        Ok(())
    }

    fn check_margin(&mut self, eng: &mut dyn Engine, cx: &mut Ctx, time: &Time) {
        self.margin_at = time.now();
        cx.clock.set(self.margin_at);
        match eng.margin(cx) { Ok(m) => self.margin = m, Err(e) => return self.failed("margin check", e) }
        if self.margin.as_ref().is_some_and(|m| m["ok"] == false) { self.margin_at = f64::NEG_INFINITY }      // no value came, so nothing was checked → again on the next tick, not in 60 seconds
    }

    fn ticks(&mut self, eng: &mut dyn Engine, cx: &mut Ctx, time: &Time) -> Res<()> {
        if !hold(eng, cx, false) { return Ok(()) }                                  // an exchange that blocks us is asked only once in 30 seconds → no decisions in between either. Missing prices (px_bad) are also settled by the rounds that run
        let (mut bad, mut miss, mut px_now, had) = (false, vec![], serde_json::Map::new(), self.px.keys().cloned().collect::<Vec<_>>());      // holding (position id or symbol) → its price on this tick. One that did not come is absent — the desk makes the unrealised P&L of it (desk/account.rs)
        if cx.waiting(eng.name()) || !cx.unsold.is_empty() { cx.clock.set(time.now()); if let Err(e) = eng.redo(cx) { self.failed("order check", e) } }
        for mut g in eng.guard_targets() {
            self.beat(eng, cx, time.now())?;                                  // one price can take 12 seconds — with several holdings that is longer than the expiry
            cx.clock.set(time.now());
            let px = match cx.price(&g.inst_id, &g.symbol) { Ok(p) => p, Err(e) => { eprintln!("tick price skipped {}: {e}", g.pid); bad = true; self.px.remove(&g.pid); miss.push(g.pid); continue } };
            px_now.insert(g.pid.clone(), px.into());
            let Some(ex) = evaluate_tick(&mut g.pos, px) else { continue };
            if !eng.waiting() { self.check_margin(eng, cx, time) }                       // liquidation comes first — a price beyond both the stop and the liquidation price (a jump, the first tick after a restart) is not booked as a stop
            if !eng.open_ids().contains(&g.pid) { continue }
            cx.clock.set(time.now());
            match eng.guard_close(cx, &g.pid, ex.reason) {
                Ok(()) if cx.waiting_pid(&g.pid) => {}                                 // still asking how the closing order ended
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
        if !self.px.keys().eq(&had) { self.status(eng, cx, time.now()) }                          // so that a price that broke off or came back does not wait for the next heartbeat
        if !eng.waiting() && time.now() - self.margin_at >= MARGIN_S { self.check_margin(eng, cx, time) }
        cx.clock.set(time.now());
        if eng.continuous() { self.set_block(eng, cx) }
        if let Err(e) = eng.on_tick(cx) { self.failed("tick", e) }
        if !cx.why.borrow().is_empty() { (self.why, self.judged_at) = (cx.why.take().into(), Some(time.now())) }      // an engine that judges on every tick
        if cx.broken.is_none() && !eng.waiting() && time.now() - self.control_at >= CONTROL_S {      // while covering, coins already sent are finished too. New rebalancing is blocked by the engine (wind_down)
            self.control_at = time.now();
            cx.clock.set(self.control_at);
            if let Err(e) = eng.control(cx, self.control_at) { self.failed("rebalancing", e) }
        }
        let now = time.now();
        let open = eng.open_ids();
        cx.unsold.retain(|p| open.contains(p));                                  // a stop or a liquidation on the same tick has closed it already
        bad |= eng.blocked(now) || !cx.unsold.is_empty();
        self.px_bad = if bad { self.px_bad.or(Some(now)) } else { None };
        if let Some(t) = self.px_bad.filter(|t| now - t >= self.cfg.px_fail_s && now - self.px_look >= self.cfg.px_fail_s) {
            self.px_look = now;
            if self.px.is_empty() && cx.sees_any(&eng.probe(&cx.ledger()?.open_symbols(eng.name())?)).is_err() { return Err(format!("{} s without a price or order book not received for what is held — {HANDOVER}", self.cfg.px_fail_s)) }
            if now - self.px_told >= 3600.0 {                                      // handing over would not make it better → keep the seat and go on watching what can be seen
                self.px_told = now;
                miss.extend(cx.unsold.iter().cloned());
                miss.dedup();
                cx.tell(format!("for {:.0} s some holdings cannot be watched or closed because a price or order book is missing — {}. The rest is still watched", now - t, if miss.is_empty() { "waiting to close".into() } else { miss.join(", ") }));
            }
        }
        Ok(())
    }

    /// Looks again for a reason to block new entries (errors, stop switch).
    fn set_block(&self, eng: &dyn Engine, cx: &mut Ctx) {
        let (now, (a, b)) = (cx.clock.time(), self.cfg.window);
        cx.entry_block = match (&self.fault, cx.engine_paused(eng.name())) {
            _ if b == Some(0.0) => Some(CLOSED.into()),                                     // these three first: by this text the strategy knows that it is only to wind down (wind_down)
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
        let _ = hold(eng, cx, true);      // it always runs — this bar is judged only once, so putting it off to the next round would miss it
        if cx.md_down_s() >= MD_DOWN_S { cx.md_look() }
        cx.clock.set(time.now());
        self.set_block(eng, cx);
        if let Some(b) = &cx.entry_block { eprintln!("{}: no new entries: {b}", eng.name()) }
        if let Err(e) = eng.on_bar_close(cx) { self.failed("bar decision", e) }
        if eng.continuous() || (close.is_none() && cx.why.borrow().is_empty()) { return }      // when nothing was compared on the bar looked at again after a start, keep the decision from before the restart (some engines compare only within 1 hour of the close)
        let now = time.now();
        let mut why = cx.why.take();
        if cx.arrived.is_some() { why = merged(&self.why, why) }
        (self.why, self.judged_at, self.judged_s) = (why.into(), Some(now), close.map(|c| ((now - c) * 10.0).round() / 10.0));
    }
}

/// Only the symbols that came late were judged again — the values of those judged in time stay.
pub fn merged(old: &serde_json::Value, new: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    old.as_array().into_iter().flatten().filter(|o| !new.iter().any(|w| w["who"] == o["who"] && w["what"] == o["what"])).chain(&new).cloned().collect()
}

/// Start of a round: tells the quotes side what is held. Returns whether to run.
fn hold(eng: &dyn Engine, cx: &Ctx, must: bool) -> bool { cx.hold(eng.guard_targets().into_iter().map(|g| g.inst_id).chain(eng.held().into_iter().map(|h| h.0)), must) }

/// However it ends (error, panic), the seat is given up. Otherwise it would restart again and again under the same name, writing new heartbeats, and the second program could never cover.
pub fn run(eng: &mut dyn Engine, cx: &mut Ctx, time: Time, cfg: &Cfg, stop: &AtomicBool, restore: impl FnOnce(&mut dyn Engine, &mut Ctx) -> Res<()>) -> Res<()> {
    let name = eng.name().to_string();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| seat(eng, cx, time, cfg, stop, restore))).unwrap_or_else(|_| Err("panic".into()));
    if r.is_err() { if let Err(e) = cx.ledger().and_then(|l| l.lease_release(&name, &cfg.owner)) { eprintln!("releasing the seat failed (it will expire): {e}") } }
    r
}

/// Ends = stop signal (normal, lease returned) · end of the virtual clock (normal) · lease lost (error). restore is called after the lease is taken.
fn seat(eng: &mut dyn Engine, cx: &mut Ctx, mut time: Time, cfg: &Cfg, stop: &AtomicBool, restore: impl FnOnce(&mut dyn Engine, &mut Ctx) -> Res<()>) -> Res<()> {
    let name = eng.name().to_string();
    let old = written(cfg);
    cx.notes = serde_json::from_value(old["notes"].clone()).unwrap_or_default();      // so that a restart does not wipe out alerts left just before dying (the desk reads every 5 seconds)
    let mut gone = None::<f64>;
    let mut ready = Err("not asked yet".to_string());                           // are quotes visible — in a round that rests because the exchange blocks us, the previous answer stays: saying 'starting' and then not taking the returned seat in the next round would leave it with the second program for 10 minutes
    let mut l = Loop { cfg, late: vec![], unread: false, notes: Default::default(), state: "starting", last_bar: None, errors: 0, fault: None, hb: time.now(), px_bad: None, px_look: f64::NEG_INFINITY, px_told: f64::NEG_INFINITY, px: Default::default(), margin: None, margin_at: f64::NEG_INFINITY, control_at: f64::NEG_INFINITY,
                       why: old["why"].clone(), judged_at: old["judged_at"].as_f64(), judged_s: old["judged_s"].as_f64() };      // an engine on daily bars decides again only a day later — show the last decision on, with its time
    loop {
        if stop.load(Ordering::SeqCst) { return Ok(()) }
        if respec(cfg) { return Err("spec changed — starting again".into()) }
        l.hb = time.now();
        if let Some(c) = &cfg.cover {                                          // nothing is written to the status file before the seat is taken — "starting" from the main program is its request to get the seat back
            let (now, at) = (l.hb, said(cfg, cfg.status.clone(), l.hb - 30.0));
            let (row, held) = (cx.ledger()?.lease_row(&name)?, cx.ledger()?.open_symbols(&name)?);
            let (own, other) = (row.as_ref().is_some_and(|r| r.0 == cfg.owner), row.as_ref().is_some_and(|r| r.0 != cfg.owner && now - r.2 < cfg.ttl_s));      // a row of my own is still there = I died suddenly while covering → take it again without waiting
            if other && at.as_deref() == Some("running") { c.back.store(0, Ordering::SeqCst) }
            if other || !cfg.mine { gone = None }
            if other || !cfg.mine || (now - *gone.get_or_insert(now) < c.after_s && !own && !at.is_some_and(|s| BLIND.contains(&s.as_str()))) { time.sleep(1.0); continue }
            ready = cx.sees_before(eng, &held).unwrap_or(ready);
            l.hb = time.now();                                                 // asking for prices can take more than 30 seconds — with the time from before, the lease would be expired as soon as it is taken
            if let Err(e) = &ready {                    // if I see nothing either, do not take it — merely sitting on the seat would keep out whoever sees prices first
                if l.state != "waiting for quotes" { eprintln!("{name}: the seat is free but quotes not received: {e}"); l.state = "waiting for quotes" }
                time.sleep(3.0);
                continue;
            }
            if cx.ledger()?.lease_acquire(&name, &cfg.owner, l.hb, cfg.ttl_s)? { break }
            time.sleep(1.0);
            continue;
        }
        if !cfg.mine {                                                        // an engine switched off in the config, resting (its spec has a runtime other than rust) → does not compete for the seat, only waits for the spec to change
            l.state = "resting";
            (l.why, l.judged_at, l.judged_s) = (serde_json::Value::Null, None, None);      // do not send out the old decision under a new time every second
            l.status(eng, cx, l.hb);
            time.sleep(1.0);
            continue;
        }
        let held = cx.ledger()?.open_symbols(&name)?;
        ready = cx.sees_before(eng, &held).unwrap_or(ready);
        l.hb = time.now();
        match &ready {                                                         // without any price the seat is not taken ("starting" = the second program may return it)
            Ok(()) => { l.state = "starting"; if cx.ledger()?.lease_acquire(&name, &cfg.owner, l.hb, cfg.ttl_s)? { break } }
            Err(e) => { if l.state != "waiting for quotes" { eprintln!("{}: waiting for quotes: {e}", eng.name()) } l.state = "waiting for quotes" }
        }
        if cx.ledger()?.lease_row(&name)?.is_some_and(|r| r.0 != cfg.owner && r.1 == "rust" && l.hb - r.2 < cfg.ttl_s) {      // the second program holds it — only leave the request to have it back
            if let Some(p) = want(cfg) { put(cfg, &p, &json!({"owner": cfg.owner, "state": l.state, "now": l.hb})) }
        } else { l.status(eng, cx, l.hb) }
        time.sleep(3.0);                                                      // not often, since the wait asks for the price and order book of every symbol
    }
    if let Some(v) = &mut cx.live { v.lease = Some((name.clone(), cfg.owner.clone())) }
    cx.ledger()?.sit(&name, &cfg.owner);
    let taken = l.hb;                                                         // an earlier request to have the seat back is still in the file — it must not make us return the seat just taken
    cx.clock.set(time.now());                                                 // the time for alerts while restoring (the check at start) — with 0 the desk would take them for old ones and not send them
    restore(eng, cx)?;
    l.state = "running";
    if let Some(c) = &cfg.cover {
        let keep = time.now() - (c.back.load(Ordering::SeqCst) as f64) < BACK_S;
        l.state = COVERING;
        let old = written(cfg);                                                // the trading program decided anew while we waited
        (l.why, l.judged_at, l.judged_s) = (old["why"].clone(), old["judged_at"].as_f64(), old["judged_s"].as_f64());
        l.fault = Some(format!("{COVER_ONLY}{}", if keep { " · the trading program got the seat but could not start" } else { "" }));
        eprintln!("{name}: {}", l.fault.as_deref().unwrap_or(""));
    }
    let bs = eng.bar_seconds();
    if !cfg.fire_on_start { l.last_bar = Some(bar_index(time.now(), bs, cfg.close_delay)) }
    let (mut tick, mut looked, mut pending, mut missing) = (f64::NEG_INFINITY, f64::NEG_INFINITY, None::<(i64, f64)>, None::<(i64, Vec<String>)>);      // missing = the series that have not come yet for the close already judged
    l.set_block(eng, cx);                                                     // so that the screen shows why entries are blocked even before the first bar
    l.status(eng, cx, time.now());
    loop {
        let now = time.now();
        if stop.load(Ordering::SeqCst) || cfg.end.is_some_and(|e| now > e) {      // decisions and fills run to their end inside this loop, so no order is left halfway
            l.state = "stopped";
            l.status(eng, cx, now);
            cx.ledger()?.lease_release(&name, &cfg.owner)?;
            return Ok(());
        }
        if let Some(e) = cx.broken.take() {                                      // say it in the status first → the second program covers without waiting
            l.state = "save failed";
            l.fault = Some(e.clone());
            l.status(eng, cx, now);
            return Err(format!("{name}: {e}"));
        }
        if let Some(c) = cfg.cover.as_ref().filter(|c| now - c.back.load(Ordering::SeqCst) as f64 >= BACK_S && !eng.waiting() && !cx.waiting(&name) && said(cfg, want(cfg), taken.max(now - 30.0)).as_deref() == Some("starting")) {      // the main program is back
            c.back.store(now as u64, Ordering::SeqCst);
            eprintln!("{name}: the trading program is back — returning the seat");
            l.status(eng, cx, now);                                             // alerts that came after the last heartbeat
            cx.ledger()?.lease_release(&name, &cfg.owner)?;
            return Ok(());
        }
        if cx.live.as_ref().is_some_and(|v| v.lost.get()) { return Err(format!("{name}: lease lost — decisions stopped")) }
        l.beat(eng, cx, now)?;
        if now - tick >= cfg.tick_s {
            tick = now;                                                       // ticks that piled up are skipped
            if let Err(e) = l.ticks(eng, cx, &time) {
                if e.contains(HANDOVER) { l.state = "waiting for quotes"; l.status(eng, cx, time.now()) }          // the second program takes over within seconds instead of waiting (BLIND)
                return Err(e);
            }
        }
        let now = time.now();                                                 // a tick may have waited for prices past the bar close
        if now.rem_euclid(bs as f64) < cfg.close_delay { time.sleep(cfg.poll_s); continue }      // the first seconds after a close: the bar number is still the one before, but the bar the engine looks up by time is the new one and would be missing (when started just then)
        let cur = bar_index(now, bs, cfg.close_delay);
        if l.last_bar.is_none_or(|b| cur > b) && pending.is_none_or(|(b, _)| cur > b) {
            let close = (cur * bs) as f64;
            pending = Some((cur, (now + 5.0).max(close + crate::store::LATE_WAIT_MS as f64 / 1e3)));      // the same deadline as BarStore::view
        }
        if let Some((b, until)) = pending {
            let mut told = false;
            let ready = match cx.bars_ready(&eng.series(), (b * bs) as i64 * 1000, now) {
                Ok(x) => x,
                Err(e) => { if now >= until { told = true; cx.tell(format!("{}: could not read a bar file — deciding exits and entries as far as it can be read: {}", eng.name(), e.chars().take(300).collect::<String>())) } false }
            };
            if ready || now >= until {
                let late = if ready { vec![] } else { cx.late(&eng.series(), (b * bs) as i64 * 1000, now) };
                if !late.is_empty() && !told && late != l.late { cx.tell(format!("{}: bar did not arrive by the deadline — will decide exits and entries as it comes: {}", eng.name(), late.join(", "))) }      // only once while the same symbols keep missing
                missing = (!late.is_empty()).then(|| (b, late.clone()));
                l.late = late;
                pending = None;
                let first = l.last_bar.replace(b).is_none();                          // the past bar looked at again after a start says nothing about the time taken (it would show as hours)
                cx.stale = ((b * bs) as f64) < taken;
                l.bar(eng, cx, &time, (!first).then_some((b * bs) as f64));
                eprintln!("bar decision done {}: {:.1} s after the close", eng.name(), time.now() - (b * bs) as f64);
                l.status(eng, cx, time.now());
            }
        } else if let Some((b, miss)) = missing.take_if(|_| now - looked >= LATE_POLL_S) {      // a bar past the deadline: as it comes, decide the exits and entries of that same close (user, 12-28)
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
