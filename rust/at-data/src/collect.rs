//! Quote collection — same rules as the old Python collector: 8 s after a bar closes ask only for what is missing → gate → store → lock past days. A final bar is never changed; when the exchange revises one later, that is only recorded.
//! When to ask again is not decided here (door.rs). This only picks what is needed now: plan() lists the jobs and work() does them — one thread per job, so that a slow answer does not hold up other symbols.
use crate::{calendar as cal, compare::{self, Checks, Outcome}, corrected, door::{guard, Ask, Door, NOT_YET}, equity, gate, query, snapshot, store::{GRACE_MS, Row, Series, Store, Writer}, venue::{self, Kind, Place}};
use at_runtime::{data::{read_open_close, Res}, yaml};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{atomic::{AtomicBool, AtomicI64, Ordering::Relaxed}, Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

const CACHE_N: usize = 1000;
/// How long an engine waits for the bar that has just closed (LATE_WAIT_MS in at-runtime)
const LATE_WAIT_MS: i64 = 20_000;
/// First bar of a registered series whose store is empty (2017-01-01)
const SEED_MS: i64 = 1_483_228_800_000;
/// Clock drift > 2 s three times in a row = stop collecting from that exchange, < 1 s three times = resume
const CLOCK_BAD_MS: i64 = 2000;
const CLOCK_OK_MS: i64 = 1000;
const CLOCK_N: u32 = 3;
const AUTO_MAX: usize = 200;
const AUTO_PER_MIN: usize = 20;
const AUTO_IDLE_DAYS: i64 = 14;
const AUTO_BARS: i64 = 2000;
const REJECT_MS: i64 = 600_000;
const AGAIN_BARS: i64 = 300;
const HOUR: i64 = 3_600_000;
/// In the store's folder: what was compared with the second sources (compare.rs).
const CHECKS: &str = "second_source.json";
/// How long before a holiday table ends it is told.
const CALENDAR_WARN_DAYS: i64 = 30;
/// Looked at every 10 s = 5 minutes
const STUCK: u32 = 30;

/// (inst_id, bar length)
pub type Key = (String, String);

/// files = folder of the daily bars the stock engines read, state = folder holding the alert outbox, fx = daily exchange-rate file, logs = folder of the stock heartbeat lines, corrected = the table of corrected stock bars. A missing one = that work is not done.
#[derive(Clone, Default)]
pub struct Cfg { pub root: PathBuf, pub registry: PathBuf, pub snapshot: Option<PathBuf>, pub state: Option<PathBuf>, pub files: Option<PathBuf>, pub fx: Option<PathBuf>, pub logs: Option<PathBuf>, pub corrected: Option<PathBuf> }

#[derive(Clone, Default)]
struct Stat { appended: usize, conflicts: usize, rejected: usize, errors: usize, errors_run: usize, lost: usize, late: usize, holes: usize, gaps: usize, reverified: i64, last_run: i64, dry: i64, last_error: String, settle_error: String, /** traded days the calendar calls closed */ off: String, /** corrected bars that need a look */ odd: String }

struct One { place: Place, base: String, ser: Series, tick: f64, rows: Vec<Row>, seed: i64, files_to: i64, st: Stat, auto: Option<Value>, /** against the second source */ checks: Checks }
#[derive(Default)]
struct Clock { drift: Option<i64>, at: i64, checked: i64, bad: u32, ok: u32, paused: bool }

#[derive(Default)]
pub(crate) struct State { series: BTreeMap<Key, One>, clocks: BTreeMap<Place, Clock>, busy: HashSet<String>, refused: HashMap<Key, (String, i64)>, added: Vec<i64>, told: BTreeMap<(&'static str, String), String>, done: HashMap<&'static str, i64>, /** second_source.json as it was written last, and why it could not be */ checks: (String, String) }

pub struct Svc { pub cfg: Cfg, pub door: Arc<Door>, pub(crate) st: Mutex<State>, w: Mutex<Writer>, fresh: Condvar, reg: Mutex<()>, /** Err = no stock is collected */ corrected: Res<corrected::Table>, pub(crate) px: Mutex<crate::price::Prices>, beat: AtomicI64, unsent: AtomicBool }

/// One job. The number = the exchange's time when we asked — however late the answer, a bar is judged by whether it was closed then.
pub enum Job { Clock(Place), Bars(Vec<(Key, Ask)>, i64), Again(Key, Ask, i64), Stock(Key, Ask), /** a close at the second source: its day */ Second(Key, Ask, i64) }

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
/// None = stocks: a session calendar, not an exchange clock.
fn clock_of(p: Place) -> Option<Place> { p.exchange().map(|x| x.clock_of()) }
fn no_pages(p: Place) -> String { format!("{} is not an exchange that gives bars page by page", p.door()) }
/// A venue of the door that only serves the comparison: when it refuses, a day is not compared and nothing else waits.
fn only_checks(venue: &str) -> bool { Place::ALL.iter().any(|p| p.stocks().and_then(|s| s.second_source()).is_some_and(|x| x.by.name() == venue)) }
/// Keys of the two alerts of the comparison: a day that differs, a check that is dead.
fn differs(k: &Key, d: i64) -> (&'static str, String) { ("differs", format!("{} {}", mark(k), cal::iso(d))) }
fn blind(k: &Key) -> (&'static str, String) { ("second source", mark(k)) }
fn mark(k: &Key) -> String { format!("{} {}", k.0, k.1) }
fn tail(mut r: Vec<Row>) -> Vec<Row> { r.split_off(r.len().saturating_sub(CACHE_N)) }

impl One {
    fn last(&self) -> Option<i64> { self.rows.last().map(|r| r.open_time) }
    /// The last bar that should be stored by now
    fn expected(&self, now: i64) -> Option<i64> {
        match self.place.kind() { Kind::Stocks(s) => s.calendar().session(s.calendar().last_done(now)).map(|x| x.0), Kind::Exchange(_) => Some((now - GRACE_MS).div_euclid(self.ser.step) * self.ser.step - self.ser.step) }
    }
    /// Days for which the market's closed days are still known.
    fn days_left(&self, now: i64) -> Option<i64> { self.place.stocks()?.calendar().days_left(now) }
    fn behind(&self, now: i64) -> bool { self.last() < self.expected(now) || self.place.stocks().is_some_and(|s| self.files_to < s.calendar().last_done(now)) }
    /// A bar that is due has not come for 5 minutes (stocks: as long as that market says). With no bar at all: one bar + 5 minutes of empty answers only
    fn stale(&self, now: i64) -> bool { self.days_left(now).is_some_and(|n| n < 0) || self.last().map_or(self.st.dry > 0 && now - self.st.dry > self.ser.step + 300_000, |l| self.expected(now - self.place.stocks().map_or(300_000, |s| s.late_ms())).is_some_and(|e| l < e)) }
    /// The session to compare now and what to ask, once its bar is stored. fixed = its corrected bars.
    fn second(&mut self, fixed: &[corrected::Entry], now: i64) -> Option<(i64, Ask)> {
        let s = self.place.stocks()?;
        let (x, c) = (s.second_source()?, s.calendar());
        let last = c.last_done(now);
        if self.last() < Some(c.session(last)?.0) { return None }
        let rows = &self.rows;
        let stored = |d: i64| {
            let open = c.session(d)?.0;
            let r = &rows[rows.binary_search_by_key(&open, |r| r.open_time).ok()?];      // no bar of that day = nothing to compare, and it says so
            Some((fixed.iter().find(|e| e.day == d).map_or(r.close, |e| e.px[3]), r.base_vol))
        };
        let d = compare::due(&mut self.checks, c, last, now, stored)?;
        Some((d, Ask::of(x.by.url(&self.base, c.session(d)?.1))))
    }
    fn ask(&self, tf: &str, srv: i64) -> Res<Ask> {
        let (step, since) = (self.ser.step, self.last().map_or(self.seed, |l| l + self.ser.step));
        let a = Ask::of(venue::bars_url(self.place, &self.base, tf, since, srv)?);
        // with many bars behind (backfill) it does not go first
        Ok(Ask { bar: (srv - since < 50 * step).then_some((srv.div_euclid(step) * step, step)), ..a })
    }
}

impl Clock {
    /// Exchange time = our time + the drift measured every minute. None = not collecting now. Not measured for over 3 minutes = our own time.
    fn now(&self, now: i64) -> Option<i64> { if self.paused { None } else { Some(now + self.drift.filter(|_| (0..180_000).contains(&(now - self.at))).unwrap_or(0)) } }
}

impl Svc {
    /// Opens the store (one writing process) and tidies up what a crash in the middle of a write left.
    pub fn open(cfg: Cfg, door: Arc<Door>) -> Res<Arc<Svc>> {
        let mut w = Store { root: cfg.root.clone() }.writer()?;
        let mut st = State::default();
        let reg = yaml::read(&cfg.registry)?;
        for x in reg["instruments"].as_array().filter(|a| !a.is_empty()).ok_or_else(|| format!("{}: no symbols", cfg.registry.display()))? {
            let id = x["inst_id"].as_str().ok_or_else(|| format!("registry defect: no inst_id {x}"))?;
            for tf in x["tfs"].as_array().filter(|a| !a.is_empty()).ok_or_else(|| format!("registry defect: {id} has no bar length"))? {
                let k = (id.to_string(), tf.as_str().unwrap_or("").to_string());
                let tick = if x["tick_size"].is_null() { 0.0 } else { x["tick_size"].as_f64().filter(|t| *t > 0.0).ok_or_else(|| format!("registry defect: {id} tick_size {}", x["tick_size"]))? };
                let mut o = One::new(&k, tick).map_err(|e| format!("registry defect: {e}"))?;
                if let (Some(_), Some(d)) = (o.place.stocks(), &cfg.files) { o.files_to = files_day(&d.join(format!("{}_1d.parquet", o.place.symbol(&o.base)))) }
                if st.series.insert(k, o).is_some() { return Err(format!("registry defect: {id} is there twice")) }
            }
        }
        let auto = cfg.root.join("auto_registry.json");
        let auto: Vec<Value> = if auto.exists() { serde_json::from_slice(&std::fs::read(&auto).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", auto.display()))? } else { vec![] };
        for a in auto {
            let k = (a["inst_id"].as_str().unwrap_or("").to_string(), a["tf"].as_str().unwrap_or("").to_string());
            if st.series.contains_key(&k) { continue }
            match One::new(&k, 0.0) { Ok(mut o) => { o.seed = a["seed"].as_i64().unwrap_or(SEED_MS);      /* none = a series that already had bars when it was registered */ o.auto = Some(a); st.series.insert(k, o); } Err(e) => eprintln!("automatic registration skipped: {e}") }
        }
        let (now, mut bad) = ((door.clock)(), vec![]);
        st.series.retain(|k, o| {      // one symbol's broken file does not stop the others. It is left out: collecting into a store wrongly seen as empty would lose the bars it has
            let r = w.recover(&o.ser).and_then(|fixed| {
                if fixed > 0 { eprintln!("{} cleaned up {fixed} files whose writing broke off (repairs.jsonl)", mark(k)) }
                if let Err(e) = w.settle(&o.ser, now) { o.st.settle_error = e }      // a failed lock or merge does not stop the start
                w.read(&o.ser)
            });
            match r { Ok(r) => { o.rows = tail(r); true } Err(e) => { bad.push(format!("[marketdata] {} left out of the collection, its store could not be read (needs a restart after the repair) — {e}", mark(k))); false } }
        });
        if st.series.is_empty() { return Err(bad.join(" · ")) }
        for p in st.series.values().filter_map(|o| clock_of(o.place)) { st.clocks.entry(p).or_default(); }
        let table = cfg.corrected.as_deref().map_or(Ok(Default::default()), corrected::read);
        if let Err(e) = &table { bad.push(format!("[marketdata] the table of corrected bars could not be read, no stocks are collected (coins go on) — {e}")) }
        let p = cfg.root.join(CHECKS);
        let seen = if p.exists() { std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| Ok((compare::read(&t)?, t))) } else { Ok(Default::default()) };
        match seen {
            Ok((mut all, text)) => {
                for (k, o) in st.series.iter_mut() {
                    let (Some(l), Some(x)) = (all.remove(&k.0), o.place.stocks().and_then(|s| s.second_source())) else { continue };
                    o.checks = l;
                    for e in table.iter().filter_map(|t| t.get(&k.0)).flatten() { if let Some(c) = o.checks.get_mut(&e.day) {      // corrected since
                        c.ours = Some(e.px[3]);
                        if let (Outcome::Different, Some(t)) = (c.out, c.theirs) { c.hear(Ok((t, false)), x.within, true) }
                        c.told &= c.out == Outcome::Different;
                    } }
                    for (d, c) in o.checks.iter().filter(|x| x.1.told) { st.told.insert(if c.out == Outcome::Different { differs(k, *d) } else { blind(k) }, String::new()); }
                }
                st.checks.0 = text;
            }
            Err(e) => bad.push(format!("[marketdata] the record of comparisons with the second source could not be read, started anew (the same day may be asked for and reported once more) — {}: {e}", p.display())),
        }
        let s = Arc::new(Svc { cfg, door, corrected: table, st: Mutex::new(st), w: Mutex::new(w), fresh: Condvar::new(), reg: Mutex::new(()), px: Default::default(), beat: AtomicI64::new(now), unsent: AtomicBool::new(false) });
        s.send(&bad);
        Ok(s)
    }
    pub fn now(&self) -> i64 { (self.door.clock)() }

    /// What to do now. A picked job is not picked again until it is finished.
    pub fn plan(&self, now: i64) -> Vec<Job> {
        let (mut g, mut out) = (lock(&self.st), vec![]);
        let State { series, clocks, busy, .. } = &mut *g;
        for (p, c) in clocks.iter_mut() {
            let tag = format!("clock {}", p.door());
            if now - c.checked >= 60_000 && !busy.contains(&tag) { c.checked = now; busy.insert(tag); out.push(Job::Clock(*p)) }
            let first = c.at == 0 && busy.contains(&format!("clock {}", p.door()));
            let Some(srv) = c.now(now).filter(|_| !first) else { continue };      // collect only after the first clock measurement
            let mine = |o: &One| clock_of(o.place) == Some(*p);
            let mut due = vec![];
            let mut closing = false;
            for (k, o) in series.iter().filter(|x| mine(x.1)) {
                let tag = mark(k);
                if busy.contains(&tag) { closing = true; continue }
                if o.last().is_some_and(|l| srv < l + 2 * o.ser.step + GRACE_MS) { continue }
                match o.ask(&k.1, srv) { Ok(a) if self.door.free(&a) => { due.push((k.clone(), a)); busy.insert(tag); } _ => {} }      // not time to ask yet (a series whose address cannot be made is never registered)
            }
            if !due.is_empty() { out.push(Job::Bars(due, srv)); continue }
            // Re-checks: one series at a time, and none in the first minute of an hour (bars close together there)
            let tag = format!("again {}", p.door());
            if closing || busy.contains(&tag) || now.rem_euclid(HOUR) < 60_000 { continue }
            if let Some((k, o)) = series.iter().filter(|(_, o)| mine(o) && !o.rows.is_empty() && now - o.st.reverified >= HOUR).min_by_key(|x| x.1.st.reverified) {
                let from = o.rows[0].open_time.max(o.rows[o.rows.len() - 1].open_time - (AGAIN_BARS - 1) * o.ser.step);
                if let Ok(a) = venue::bars_url(o.place, &o.base, &k.1, from, srv).map(Ask::of) {
                    let a = Ask { key: format!("again {}", a.key), ..a };
                    if self.door.free(&a) { busy.insert(tag); out.push(Job::Again(k.clone(), a, srv)) }
                }
            }
        }
        if !busy.contains("stock") {
            for (k, o) in series.iter().filter(|(_, o)| o.place.stocks().is_some() && o.behind(now)) {
                if let Some(a) = o.place.stocks().and_then(|s| s.source().url(&o.place.symbol(&o.base), now).ok()).map(Ask::of).filter(|a| self.door.free(a)) { busy.insert("stock".into()); out.push(Job::Stock(k.clone(), a)); break }
            }
        }
        if !busy.contains("second") {
            for (k, o) in series.iter_mut() {
                let Some((d, a)) = o.second(self.fixed(k), now).filter(|x| self.door.free(&x.1)) else { continue };
                if let Some(c) = o.checks.get_mut(&d) { c.ask(now) }
                busy.insert("second".into());
                out.push(Job::Second(k.clone(), a, d));
                break
            }
        }
        self.beat.store(now, Relaxed);
        out
    }

    /// One job. The "in progress" mark is cleared even after a panic — left behind, the job would not be picked again until a restart.
    pub fn work(&self, job: Job) {
        let (keys, tags): (Vec<Key>, Vec<String>) = match &job {
            Job::Clock(p) => (vec![], vec![format!("clock {}", p.door())]),
            Job::Bars(v, _) => v.iter().map(|x| (x.0.clone(), mark(&x.0))).unzip(),
            Job::Again(k, ..) => (vec![k.clone()], venue::parse_id(&k.0).and_then(|x| clock_of(x.0)).map(|p| format!("again {}", p.door())).into_iter().collect()),
            Job::Stock(k, _) => (vec![k.clone()], vec!["stock".into()]),
            Job::Second(..) => (vec![], vec!["second".into()]),      // not a failure of the collection
        };
        let left = Mutex::new(tags);
        if guard(|| self.job(job, &left)).is_none() { for k in &keys { self.failed(k, "panic".into()) } }
        for t in lock(&left).iter() { lock(&self.st).busy.remove(t); }
    }
    /// left = marks still set. Whatever finishes first is taken out here.
    fn job(&self, job: Job, left: &Mutex<Vec<String>>) {
        match job {
            Job::Clock(p) => {
                let t0 = self.now();
                let r = p.exchange().and_then(|x| x.clock()).map(|(u, read)| self.door.ask(&[Ask { first: true, ..Ask::of(u) }], 0, |_, v| { let t = read(&v); (t.is_some(), t.ok_or_else(|| "no time".into())) }));
                match r.and_then(|mut r| r.pop()) { Some(Ok(srv)) => self.clocked(p, srv - (t0 + self.now()) / 2, t0), Some(Err(e)) if e != NOT_YET => eprintln!("{} reading the clock failed: {e}", p.door()), _ => {} }      // alerts() tells when this goes on for long
            }
            Job::Bars(asks, srv) => {
                let (keys, asks): (Vec<Key>, Vec<Ask>) = asks.into_iter().unzip();
                let one = |i: usize, v: Value| {
                    let r = self.take(&keys[i], &v, srv);
                    let t = mark(&keys[i]);
                    lock(left).retain(|x| *x != t);
                    lock(&self.st).busy.remove(&t);      // release each as its answer comes — waiting for a slow neighbour (up to 5 s) would delay a bar that got "not yet" by that much
                    r
                };
                for (k, r) in keys.iter().zip(self.door.ask(&asks, 0, one)) { if let Err(e) = r { self.failed(k, e) } }
            }
            Job::Again(k, a, srv) => {
                let r = self.door.ask(&[a], 0, |_, v| match self.again(&k, &v, srv) { Ok(n) => (n > 0, Ok(())), Err(e) => (false, Err(e)) }).pop();
                let now = self.now();
                if let Some(Err(e)) = &r { eprintln!("{} checking again failed {e}", mark(&k)) }
                self.with(&k, |o| { o.st.reverified = now; if let Some(Err(e)) = r { o.st.last_error = format!("checking again {e}") } });
            }
            Job::Stock(k, a) => {
                if let Some(Err(e)) = self.door.ask(&[a], 0, |_, v| self.stock(&k, &v)).pop() { self.failed(&k, e) }
            }
            Job::Second(k, a, d) => self.compare(&k, a, d),
        }
    }

    fn fixed(&self, k: &Key) -> &[corrected::Entry] { self.corrected.as_ref().ok().and_then(|t| t.get(&k.0)).map_or(&[], |l| l) }      // a broken table was told at the start
    /// Asks the second source for the close of one session and writes down what came of it.
    fn compare(&self, k: &Key, a: Ask, d: i64) {
        let now = self.now();
        let what = self.with(k, |o| { let s = o.place.stocks()?; let c = s.calendar(); Some((s.second_source()?, c.session(d)?.1, d < c.last_done(now), o.ser.clone())) });
        let Some(Some((x, close, old, ser))) = what else { return };      // no longer collected
        let mut heard = false;
        let got = self.door.ask(&[a], 0, |_, v| { heard = true; let r = x.by.read(&v, close); (r.is_ok(), r) }).pop().unwrap_or_else(|| Err("not asked".into()));
        let got = got.and_then(|t| Ok((t, Store { root: self.cfg.root.clone() }.actions(&ser)?.iter().any(|a| a.split > 0.0 && a.open_time > close))));
        if let Err(e) = &got { eprintln!("{} {} not yet compared with the second source {}: {e}", mark(k), cal::iso(d), x.by.name()) }
        self.with(k, |o| if let Some(c) = o.checks.get_mut(&d) { c.hear(got, x.within, heard && old) });      // what an old day has lost does not come back
        self.save_checks(&mut lock(&self.st));
    }
    /// Only when something changed. A failure is told by alerts().
    fn save_checks(&self, st: &mut State) {
        let t = compare::text(st.series.iter().map(|(k, o)| (&k.0, &o.checks)));
        if t == st.checks.0 || st.checks.0.is_empty() && t == "{}" { return }
        st.checks = match crate::store::put(&self.cfg.root.join(CHECKS), t.as_bytes()) { Ok(()) => (t, String::new()), Err(e) => (std::mem::take(&mut st.checks.0), e) };
    }
    fn with<T>(&self, k: &Key, f: impl FnOnce(&mut One) -> T) -> Option<T> { lock(&self.st).series.get_mut(k).map(f) }
    fn failed(&self, k: &Key, e: String) {
        if e == NOT_YET { return }      // nothing was asked — it is picked again on the next round (0.2 s)
        eprintln!("{} collecting failed {e}", mark(k));
        self.with(k, |o| { o.st.errors += 1; o.st.errors_run += 1; o.st.last_error = e.chars().take(200).collect() });
    }

    /// One bar answer: only new final bars go through the gate → store. Returns (was anything stored, result).
    fn take(&self, k: &Key, v: &Value, srv: i64) -> (bool, Res<()>) {
        let now = self.now();
        let Some((place, ser, tick, last, seed)) = self.with(k, |o| { o.st.last_run = now; (o.place, o.ser.clone(), o.tick, o.last(), o.seed) }) else { return (false, Ok(())) };      // the symbol was dropped meanwhile
        let Some(x) = place.exchange() else { return (false, Err(no_pages(place))) };
        let got = match x.read_bars(v, false, now) { Ok(r) => r, Err(e) => return (false, Err(e)) };
        let next = seed + x.page() * ser.step;
        if got.is_empty() && last.is_none() && x.answers_window_only() && next < srv { self.with(k, |o| o.seed = next); return (true, Ok(())) }      // OKX answers only for the window asked — skip the empty windows before the listing
        let mut new: Vec<Row> = got.into_iter().filter(|r| last.is_none_or(|l| r.open_time > l) && ser.closed_at(r.open_time).is_none_or(|c| c <= srv)).collect();
        if new.is_empty() { self.with(k, |o| { o.st.errors_run = 0; if last.is_none() && o.st.dry == 0 { o.st.dry = now } }); return (false, Ok(())) }
        let gaps: i64 = last.into_iter().chain(new.iter().map(|r| r.open_time)).collect::<Vec<_>>().windows(2).map(|w| (w[1] - w[0]) / ser.step - 1).sum();      // bars on both sides came but some between are missing. Store what came; what the re-check cannot fill a person looks at
        let mut w = lock(&self.w);
        let now = self.now();                                    // up to and including the wait for the store — writing the time of receipt would make a late bar look punctual
        for r in &mut new { r.ingested_at = now }
        let a = match w.append(&ser, new.clone(), tick, srv) { Ok(a) => a, Err(e) => return (false, Err(e)) };
        let settled = if a.added > 0 { w.settle(&ser, srv) } else { Ok(0) };      // lock past days at once — so that thousands of day files do not pile up
        drop(w);
        self.with(k, |o| {
            let s = &mut o.st;
            s.errors_run = 0;
            s.appended += a.added;
            s.conflicts += a.conflicts;
            s.rejected += a.rejected;
            if a.rejected > 0 { s.last_error = a.why.clone() }
            if a.added == 0 { return }
            s.settle_error = settled.err().unwrap_or_default();
            s.gaps += gaps.max(0) as usize;
            s.lost += a.locked;
            if last.is_some_and(|l| now > l + 2 * ser.step + LATE_WAIT_MS) { s.late += 1 }      // it missed the engine's first decision (which is made again once the bar is there)
            for r in &mut new { r.gate_version = gate::GATE_VERSION; if a.warn.contains(&r.open_time) { r.flag |= gate::OUTLIER_WARN } }
            let l = o.last();
            o.rows.extend(new.into_iter().filter(|r| l.is_none_or(|l| r.open_time > l)));      // a re-check may have read these from the store and put them in meanwhile
            o.rows = tail(std::mem::take(&mut o.rows));
        });
        if a.rejected > 0 { eprintln!("{} {} bars set aside: {}", mark(k), a.rejected, a.why) }
        self.fresh.notify_all();
        (a.added > 0, Ok(()))
    }

    /// Asks for the last 300 bars again and compares them with the stored ones — a difference is only written to conflicts.jsonl. Returns the number of bars compared.
    fn again(&self, k: &Key, v: &Value, srv: i64) -> Res<usize> {
        let Some((place, ser, tick, first, last, known)) = self.with(k, |o| (o.place, o.ser.clone(), o.tick, o.rows.first().map(|r| r.open_time), o.last(), o.rows.iter().rev().take_while(|r| o.last().is_some_and(|l| r.open_time > l - AGAIN_BARS * o.ser.step)).count())) else { return Ok(0) };
        let rows: Vec<Row> = place.exchange().ok_or_else(|| no_pages(place))?.read_bars(v, false, self.now())?.into_iter().filter(|r| first.is_some_and(|f| r.open_time >= f) && last.is_some_and(|l| r.open_time <= l)).collect();
        let n = rows.len();
        if n < known { return Err(format!("short answer — of {known} saved bars only {n} came")) }
        let mut w = lock(&self.w);
        let a = w.append(&ser, rows, tick, srv)?;
        let all = if a.added > 0 { Some(tail(w.read(&ser)?)) } else { None };      // a hole in a day not locked yet was filled. Replaced while holding the store lock — released, the old list would overwrite a bar that came in meanwhile
        self.with(k, |o| { o.st.conflicts += a.conflicts; o.st.holes = a.locked; o.st.rejected += a.rejected; if a.rejected > 0 { o.st.last_error = a.why } if let Some(r) = all { o.rows = r } });
        Ok(n)
    }

    fn stock(&self, k: &Key, v: &Value) -> (bool, Res<()>) {
        let now = self.now();
        let Some((place, base, ser, seed, own)) = self.with(k, |o| { o.st.last_run = now; (o.place, o.base.clone(), o.ser.clone(), o.seed, o.auto.is_none()) }) else { return (false, Ok(())) };
        let table = match &self.corrected { Ok(t) => t, Err(e) => return (false, Err(format!("table of corrected bars: {e}"))) };      // without it a wrong bar would be stored for good
        let mut y = match place.stocks().ok_or_else(|| format!("{} is not a stock market", place.door())).and_then(|s| s.source().read(s, &base, v)) { Ok(y) => y, Err(e) => return (false, Err(e)) };
        let odd = table.get(&k.0).map_or(vec![], |l| corrected::lay(&mut y, l)).join(" · ");
        let (sym, off) = (place.symbol(&base), ser.calendar().map_or(vec![], |c| y.off_calendar(c, c.day_of(seed))));
        let mut w = lock(&self.w);
        let dir = self.cfg.files.as_deref().filter(|_| own);
        let (files, mut kept) = equity::keep(&mut w, &ser, dir, &sym, &y, seed, now);
        let mut more = kept.as_ref().is_ok_and(|a| a.added == equity::PART);
        while more {
            drop(w);
            std::thread::sleep(Duration::from_millis(1));      // locking again right after the release would starve whoever is waiting
            w = lock(&self.w);
            let r = equity::store(&mut w, &ser, &y, seed, now);
            more = r.as_ref().is_ok_and(|a| a.added == equity::PART);
            kept = kept.and_then(|a| r.map(|b| crate::store::Added { added: a.added + b.added, rejected: a.rejected + b.rejected, locked: a.locked + b.locked, why: if b.why.is_empty() { a.why } else { b.why }, ..b }));
        }
        let rows = w.read(&ser);
        drop(w);
        let to = dir.map(|d| files_day(&d.join(format!("{sym}_1d.parquet"))));
        let ok = self.with(k, |o| {
            if files.is_ok() && kept.is_ok() && rows.is_ok() { o.st.errors_run = 0 }
            if let Ok(r) = &rows { o.rows = tail(r.clone()) }
            if let Some(t) = to { o.files_to = t }
            o.st.off = off.first().map_or(String::new(), |d| format!("{} and others, {} days", cal::iso(*d), off.len()));
            if !off.is_empty() { o.st.last_error = format!("traded bars came for a day the calendar has closed: {}", o.st.off) }
            o.st.odd = odd;
            if let Ok(a) = &kept { o.st.appended += a.added; o.st.rejected += a.rejected; o.st.lost += a.locked; if a.rejected > 0 { o.st.last_error = a.why.clone() } }
            !o.behind(now)
        });
        self.fresh.notify_all();
        (ok == Some(true), files.map(|_| ()).and(kept.map(|_| ())).and(rows.map(|_| ())))
    }

    /// Records exchange time − our time. Whether a bar is final is judged by exchange time, so a drift could make a running bar look final.
    pub fn clocked(&self, p: Place, drift: i64, now: i64) {
        let mut st = lock(&self.st);
        let c = st.clocks.entry(p).or_default();
        (c.drift, c.at) = (Some(drift), now);
        (c.bad, c.ok) = if drift.abs() > CLOCK_BAD_MS { (c.bad + 1, 0) } else { (0, if drift.abs() < CLOCK_OK_MS { c.ok + 1 } else { 0 }) };
        if !c.paused && c.bad >= CLOCK_N { c.paused = true; eprintln!("{} clock off by {drift}ms {CLOCK_N} times — collection stopped", p.door()) } else if c.paused && c.ok >= CLOCK_N { c.paused = false; eprintln!("{} clock is back {drift}ms — collection goes on", p.door()) }
    }

    /// Is the series registered? If not, check that the exchange has it and register it. Ok(true) = bars are there, Ok(false) = being fetched, Err = refused.
    pub fn ensure(&self, id: &str, tf: &str) -> Res<bool> {
        let (k, now) = ((id.to_string(), tf.to_string()), self.now());
        let have = || self.with(&k, |o| { if let Some(a) = &mut o.auto { a["last_req"] = now.into() } !o.rows.is_empty() });
        if let Some(b) = have() { return Ok(b) }
        let _one = lock(&self.reg);
        if let Some(b) = have() { return Ok(b) }
        {
            let mut st = lock(&self.st);
            if let Some((why, _)) = st.refused.get(&k).filter(|r| r.1 > now) { return Err(why.clone()) }
            st.added.retain(|t| *t > now - 60_000);
            if st.added.len() >= AUTO_PER_MIN { return Err(format!("limit of automatic registrations per minute {AUTO_PER_MIN} (try again in a moment)")) }
        }
        let full = lock(&self.st).series.values().filter(|o| o.auto.is_some()).count() >= AUTO_MAX;
        let r = if full { Err((format!("limit of automatic registrations {AUTO_MAX}"), REJECT_MS)) } else { One::new(&k, 0.0).map_err(|e| (e, REJECT_MS)).and_then(|o| self.listed(o.place, &o.base).map(|_| o)) };
        let mut o = match r {
            Ok(o) => o,
            Err((why, ms)) => { eprintln!("automatic registration rejected {id} {tf}: {why}"); lock(&self.st).refused.insert(k, (why.clone(), now + ms)); return Err(why) }
        };
        o.rows = tail(lock(&self.w).read(&o.ser)?);      // a series dropped and asked for again gives what is stored at once
        o.seed = now - AUTO_BARS * o.ser.step * if o.place.stocks().is_some() { 3 } else { 2 } / 2;
        let (venue, market) = o.place.folder();
        o.auto = Some(json!({"inst_id": id, "tf": tf, "added": now, "last_req": now, "seed": o.rows.is_empty().then_some(o.seed),
            "spec": {"inst_id": id, "venue": venue, "market": market, "base": o.base, "venue_symbol": o.place.registry_name(&o.base), "tfs": [tf], "calendar_id": o.place.calendar_id(), "zero_vol_policy": "native_zero", "ref_inst_id": "", "pinned": false}}));
        let (ready, clock) = (!o.rows.is_empty(), clock_of(o.place));
        let mut st = lock(&self.st);
        if let Some(c) = clock { st.clocks.entry(c).or_default(); }
        st.series.insert(k, o);
        st.added.push(now);
        self.save_auto(&st)?;
        eprintln!("automatic registration {id} {tf} — from {AUTO_BARS} bars back");
        Ok(ready)
    }

    /// Is the symbol traded on the exchange now? Err = (why, when to look again) — when it could not be checked, again in 1 minute.
    fn listed(&self, p: Place, base: &str) -> Result<(), (String, i64)> {
        let sym = p.symbol(base);
        let none = || (format!("{} has no {sym}", p.door()), REJECT_MS);
        let fail = |e: String| if e.contains("HTTP 404") { none() } else { (format!("the check failed {e}"), 60_000) };
        if let Some(s) = p.stocks() { return self.door.one(Ask::of(s.source().url(&sym, self.now()).map_err(fail)?), 3_000).and_then(|v| s.source().read(s, base, &v)).map(|_| ()).map_err(fail) }
        if self.contracts(p, base).map_err(fail)?.is_some() { Ok(()) } else { Err(none()) }
    }
    /// How many coins one unit of quantity is. None = the symbol is not traded now.
    pub(crate) fn contracts(&self, p: Place, base: &str) -> Res<Option<f64>> {
        let (url, read) = p.exchange().and_then(|x| x.listing(base)).ok_or("an exchange without symbol information")?;
        let v = self.door.keep(&format!("listed {url}"), HOUR, || self.door.one(Ask { first: true, ..Ask::of(url.clone()) }, 3_000).and_then(|v| read(&v)).map(|m| json!(m)));
        let v = match v { Err(e) if e.contains("-1121") || e.contains("51001") => return Ok(None), v => v? };      // the exchange answers "no such symbol"
        Ok(v[p.symbol(base)].as_f64())
    }

    fn save_auto(&self, st: &State) -> Res<()> {
        let rows: Vec<&Value> = st.series.values().filter_map(|o| o.auto.as_ref()).collect();
        crate::store::put(&self.cfg.root.join("auto_registry.json"), &serde_json::to_vec_pretty(&rows).map_err(|e| e.to_string())?)
    }

    /// Housekeeping done once a day or once an hour. Called every minute.
    pub fn keep_house(&self, now: i64) {
        let (hour, day, at) = (now.div_euclid(HOUR), now.div_euclid(cal::DAY_MS), now.rem_euclid(cal::DAY_MS) / 60_000);
        let turn = |what: &'static str, n: i64| lock(&self.st).done.insert(what, n) != Some(n);
        let told = |r: Res<()>| if let Err(e) = r { self.send(&[format!("[marketdata] cleaning up failed: {e}")]) };
        if turn("auto", hour) {
            let mut st = lock(&self.st);
            st.series.retain(|k, o| { let keep = o.auto.as_ref().is_none_or(|a| now - a["last_req"].as_i64().unwrap_or(now) <= AUTO_IDLE_DAYS * cal::DAY_MS); if !keep { eprintln!("{} automatic registration, collection ended (nobody asked for it for {AUTO_IDLE_DAYS} days)", mark(k)) } keep });
            told(self.save_auto(&st));
        }
        if at >= 5 && turn("lock", day) {
            let all: Vec<(Key, Series)> = lock(&self.st).series.iter().map(|(k, o)| (k.clone(), o.ser.clone())).collect();
            for (k, s) in all {      // one series at a time — so that a bar closing now need not wait for the whole housekeeping to be stored
                let r = { let mut w = lock(&self.w); w.settle(&s, now).and_then(|_| w.gc(&s, now)) };
                self.with(&k, |o| o.st.settle_error = r.err().unwrap_or_default());
            }
        }
        if let Some(to) = self.cfg.snapshot.as_ref().filter(|_| at >= 15 && turn("copy", day)) {
            told(snapshot::export(&self.cfg.root, to, now, (day + 3).rem_euclid(7) == 6).map(|c| { println!("snapshot {c:?}"); if !c.mismatch.is_empty() { self.send(&[format!("[marketdata] snapshot: {} hashes, the copy does not match — {:?}", c.mismatch.len(), &c.mismatch[..c.mismatch.len().min(3)])]) } }));
        }
    }

    /// Only new or changed troubles (a running count only when it gains a digit), and once when one clears.
    pub fn alerts(&self, now: i64) -> Vec<String> {
        let rest = self.door.status();
        let mut st = lock(&self.st);
        let mut cur: BTreeMap<(&'static str, String), (String, String)> = BTreeMap::new();
        for (k, o) in &st.series {
            let s = &o.st;
            let mut count = |what, n: usize, msg: String| if n > 0 { cur.insert((what, mark(k)), (n.to_string().len().to_string(), msg)); };
            count("conflict", s.conflicts, format!("{} conflicts so far (not saved, conflicts.jsonl)", s.conflicts));
            count("rejected", s.rejected, format!("{} bars rejected by the gate so far — {}", s.rejected, s.last_error));
            count("late", s.late, format!("bars that came after the engines' waiting time (close +{} s): {} so far", LATE_WAIT_MS / 1000, s.late));
            count("gaps", s.gaps, format!("bars missing inside an exchange's answer: {} so far", s.gaps));
            count("lost", s.lost, format!("bars that came too late for a locked day and could not be saved: {} so far — a hole in the store", s.lost));
            let mut on = |what, yes: bool, val: String, msg: String| if yes { cur.insert((what, mark(k)), (val, msg)); };
            on("holes", s.holes > 0, s.holes.to_string(), format!("{} bars missing on locked days of the store (the last {AGAIN_BARS} bars compared with the exchange)", s.holes));
            on("settle", !s.settle_error.is_empty(), s.settle_error.clone(), format!("locking or merging failed — {}", s.settle_error));
            on("closed", !s.off.is_empty(), s.off.clone(), format!("traded bars came for a day the calendar has closed: {} — they are not saved, correct the holiday table (docs/DEVELOPMENT.md)", s.off));
            on("corrected", !s.odd.is_empty(), s.odd.clone(), format!("look at the table of corrected bars (config/corrected_bars.txt): {}", s.odd));
            on("errors", s.errors_run >= 3, String::new(), format!("collecting failed {} times in a row — {}", s.errors_run, s.last_error));
            on(blind(k).0, compare::dead(&o.checks), String::new(), format!("not compared with the second source for {} sessions or more in a row — the comparison has stopped, look into it. Last reason: {}", compare::DEAD, o.checks.values().next_back().map_or("", |c| &c.why)));
            on("stale", o.stale(now), String::new(), o.last().map_or("bars did not arrive at all — the exchange gives only empty answers".into(), |l| format!("bars are late — last finished one {} UTC", at_core::fill::py_naive_str(l * 1000))));
        }
        for (k, o) in &st.series { for (d, c) in o.checks.iter().filter(|x| x.1.out == Outcome::Different) { cur.insert(differs(k, *d), (String::new(), format!("the close differs from the second source: saved {} · {} {} — see which one is right. If the saved one is wrong, add a line for that day to config/corrected_bars.txt (docs/DEVELOPMENT.md)", c.ours.unwrap_or(f64::NAN), o.place.stocks().and_then(|s| s.second_source()).map_or("", |x| x.by.name()), c.theirs.unwrap_or(f64::NAN)))); } }
        if !st.checks.1.is_empty() { cur.insert(("records", "record of comparisons with the second source".into()), (String::new(), format!("could not be saved — {}", st.checks.1))); }
        for s in st.series.values().filter_map(|o| o.place.stocks()) {
            let c = s.calendar();
            if let (Some(n), Some(to)) = (c.days_left(now).filter(|n| *n <= CALENDAR_WARN_DAYS), c.known_to()) { cur.insert(("calendar", format!("{} stocks", s.country())), ((n < 0).to_string(), format!("the holiday table {1} on {0} — bars after that cannot be fetched. Extend the table (docs/DEVELOPMENT.md)", cal::iso(to), if n < 0 { "ended" } else { "ends" }))); }
        }
        for (p, c) in st.clocks.iter().filter(|x| x.1.paused) { cur.insert(("clock", p.door().into()), (String::new(), format!("clock off by {}ms — collection stopped", c.drift.unwrap_or(0)))); }
        for (p, c) in st.clocks.iter().filter(|x| now - x.1.at > 600_000 && !rest.get(x.0.door()).is_some_and(|r| r["resting"] == true)) { cur.insert(("noclock", p.door().into()), (String::new(), format!("could not read the exchange's clock — since {} finished bars are judged by our own clock", if c.at == 0 { "the start".into() } else { at_core::fill::py_naive_str(c.at * 1000) }))); }
        for (v, s) in rest.iter().filter(|x| x.1["resting"] == true && !only_checks(x.0)) { cur.insert(("rest", v.to_string()), (String::new(), format!("blocked by the exchange — resting: {}", s["why"].as_str().unwrap_or("")))); }
        if self.unsent.swap(false, Relaxed) { st.told.clear() }      // the last ones could not be written — tell every present trouble again
        let mut out = vec![];
        for (k, (val, msg)) in &cur { if st.told.get(k) != Some(val) { out.push(format!("[marketdata] {} {msg}", k.1)); st.told.insert(k.clone(), val.clone()); } }
        st.told.retain(|k, _| { let gone = !cur.contains_key(k) && ["errors", "stale", "closed", "corrected", "clock", "noclock", "settle", "rest", "second source", "records"].contains(&k.0); if gone { out.push(format!("[marketdata] {} cleared: {}", k.1, k.0)) } !gone });
        let State { series, told, .. } = &mut *st;
        for (k, o) in series {
            for (d, c) in &mut o.checks { c.told = told.contains_key(&differs(k, *d)) }
            if let (true, Some(c)) = (told.contains_key(&blind(k)), o.checks.values_mut().next_back()) { c.told = true }
        }
        self.save_checks(&mut st);
        out
    }
    /// Puts them in the alert outbox (a scheduled job sends them).
    pub fn send(&self, lines: &[String]) {
        if lines.is_empty() { return }
        let text = lines.iter().take(20).cloned().chain((lines.len() > 20).then(|| format!("[marketdata] and {} more", lines.len() - 20))).collect::<Vec<_>>().join("\n");
        eprintln!("{text}");
        if let Some(d) = &self.cfg.state { if let Err(e) = at_runtime::desk::alert(d, self.now() as f64 / 1000.0, "info", &text) { eprintln!("{e}"); self.unsent.store(true, Relaxed) } }
    }

    /// Repeats in the background. It goes on after a panic, and the first one is told.
    pub fn every(self: &Arc<Self>, what: &'static str, gap: Duration, mut f: impl FnMut(&Arc<Self>) + Send + 'static) {
        let (s, mut told) = (self.clone(), false);
        std::thread::spawn(move || loop {
            let t = std::time::Instant::now();
            if guard(|| f(&s)).is_none() && !std::mem::replace(&mut told, true) { guard(|| s.send(&[format!("[marketdata] {what}: panic — it is tried again and again, but this work may not be getting done (look at the log)")])); }
            std::thread::sleep(gap.saturating_sub(t.elapsed()));
        });
    }

    /// Starts running (never returns).
    pub fn run(self: &Arc<Self>) {
        self.watch(Duration::from_secs(10), || std::process::exit(1));
        let mut n = 0u64;
        self.every("housekeeping", Duration::from_secs(60), move |s| { n += 1; if n > 1 { s.keep_house(s.now()) } });
        let mut n = 0u64;
        self.every("alert check", Duration::from_secs(60), move |s| { n += 1; if n > 2 { s.send(&s.alerts(s.now())) } });      // bars that are behind right after the start are not reported
        if let Some(d) = self.cfg.state.clone() {
            let (mut days, mut old) = (crate::day::Days::new(d.clone(), self.cfg.logs.clone()), crate::archive::Archive::new(d));
            self.every("the day of the stocks", Duration::from_secs(10), move |s| s.send(&days.step(s.now())));
            self.every("extending the data files", Duration::from_secs(60), move |s| s.send(&old.step(&s.door)));
        }
        loop {
            guard(|| for j in self.plan(self.now()) { let s = self.clone(); std::thread::spawn(move || s.work(j)); });
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Waits at most `wait` until the wanted bar is stored.
    pub fn wait_for(&self, k: &Key, want: i64, wait: Duration) {
        let st = lock(&self.st);
        let _ = self.fresh.wait_timeout_while(st, wait, |s| s.series.get(k).and_then(|o| o.last()).is_some_and(|l| l < want));      // if it did not come, the caller sees that from the time of the last bar
    }

    /// Body of /bars. When the last 1,000 stored bars are not enough, the whole store is read.
    pub fn bars(&self, k: &Key, ask: query::Ask, adjust: &str) -> Res<Value> {
        let now = self.now();
        let (ser, mut rows) = self.with(k, |o| (o.ser.clone(), o.rows.clone())).ok_or("a series that is not registered")?;
        let store = Store { root: self.cfg.root.clone() };
        if ask.start.is_some_and(|s| rows.first().is_some_and(|r| s < r.open_time)) || ask.n.is_some_and(|n| n > CACHE_N as i64) { rows = store.read(&ser)? }
        let b = query::bars(&rows, ser.step, ser.calendar(), ask, now);
        let kept = if ser.calendar().is_some() && adjust != "none" { query::adjust(b.rows, &store.actions(&ser)?, adjust == "split_dividend") } else { b.rows.to_vec() };
        Ok(json!({"inst_id": k.0, "tf": k.1, "bars": kept.iter().map(|r| json!([r.open_time, r.open, r.high, r.low, r.close, r.base_vol, r.flag])).collect::<Vec<_>>(), "columns": COLUMNS,
            "gaps": b.gaps.iter().map(|g| json!([g.0, g.1, "MISSING"])).collect::<Vec<_>>(), "last_closed": b.last_closed, "lag_s": b.lag_s, "flags": b.flags, "gate_version": gate::GATE_VERSION, "adjust": adjust}))
    }

    /// Lets one jump bar that a person has checked be stored. Ok(None) = the series is not registered.
    pub fn approve(&self, k: &Key, open_time: i64, reason: &str) -> Res<Option<Value>> {
        let Some(ser) = self.with(k, |o| o.ser.clone()) else { return Ok(None) };
        let mut w = lock(&self.w);
        w.approve(&ser, open_time, reason)?;
        Ok(Some(json!({"ok": true, "series": ser.key, "approved": w.approved(&ser)})))
    }

    pub fn status(&self) -> Value {
        let now = self.now();
        lock(&self.st).series.iter().map(|(k, o)| {
            let s = &o.st;
            let mut v = json!({"inst_id": k.0, "tf": k.1, "venue": o.place.folder().0, "last_closed": o.last(), "stale": o.stale(now), "auto": o.auto.is_some(), "lag_s": o.last().map(|l| (now - l - o.ser.step) as f64 / 1000.0),
                "appended": s.appended, "conflicts": s.conflicts, "rejected": s.rejected, "errors": s.errors, "errors_run": s.errors_run, "last_error": s.last_error, "last_run": s.last_run, "lost": s.lost, "late": s.late, "holes": s.holes, "gaps": s.gaps, "reverified": s.reverified, "settle_error": s.settle_error});
            if let Some(x) = o.place.stocks().and_then(|s| s.second_source()) { v["second_source"] = compare::show(x.by.name(), &o.checks) }
            v
        }).collect()
    }
    pub fn count(&self) -> usize { lock(&self.st).series.len() }
    /// How long since the collecting loop last went round (ms). Normally 0.2 s.
    pub fn idle(&self) -> i64 { self.now() - self.beat.load(Relaxed) }
    /// If the loop has not gone round once while it was looked at STUCK times in a row (5 minutes), tell and die — Docker restarts only what is dead.
    /// Counted in looks, not in time: when the Mac sleeps and wakes, time jumps by hours but the count grows by one. `beat` is outside the locks (so a loop stuck on a lock is noticed too).
    pub fn watch(self: &Arc<Self>, gap: Duration, mut die: impl FnMut() + Send + 'static) {
        let (mut seen, mut same) = (0, 0);
        self.every("stall watch", gap, move |s| {
            let b = s.beat.load(Relaxed);
            (seen, same) = (b, if b == seen { same + 1 } else { 0 });
            if same >= STUCK { same = 0; guard(|| s.send(&["[marketdata] the collection loop has stood still for more than 5 minutes — ending the process, it starts again".into()])); die() }
        });
    }
    /// Per exchange: clock drift, paused (clock off, or resting because the exchange blocked us), number and weight of requests.
    pub fn venues(&self) -> Value {
        let mut out: BTreeMap<&str, Value> = self.door.status();
        for (p, c) in &lock(&self.st).clocks { out.entry(p.door()).or_insert_with(|| json!({"requests": {"last_min": 0, "max_min_1h": 0, "hour": 0}, "resting": false}))["drift_ms"] = json!(c.drift); if c.paused { out.get_mut(p.door()).map(|v| v["paused"] = true.into()); } }
        for v in out.values_mut() { if v["paused"].is_null() { v["paused"] = v["resting"].clone() } if v["drift_ms"].is_null() { v["drift_ms"] = Value::Null } }
        json!(out)
    }
}
pub const COLUMNS: [&str; 7] = ["open_time", "open", "high", "low", "close", "base_vol", "flag"];

/// The stocks a registry file lists, in its order: (market, base). A line that is no instrument of ours is an error, as it is for the service.
pub fn registered_stocks(registry: &std::path::Path) -> Res<Vec<(Place, String)>> {
    let v = yaml::read(registry)?;
    let all = v["instruments"].as_array().filter(|a| !a.is_empty()).ok_or_else(|| format!("{}: no symbols", registry.display()))?;
    let ids = all.iter().map(|x| x["inst_id"].as_str().and_then(venue::parse_id).ok_or_else(|| format!("registry defect: unknown symbol {}", x["inst_id"]))).collect::<Res<Vec<_>>>()?;
    Ok(ids.into_iter().filter(|x| x.0.stocks().is_some()).map(|(p, b)| (p, b.to_string())).collect())
}

impl One {
    fn new(k: &Key, tick: f64) -> Res<One> {
        let (place, base) = venue::parse_id(&k.0).ok_or_else(|| format!("{}: unknown symbol shape", k.0))?;
        if !place.collects() || !venue::has_tf(place, &k.1) { return Err(format!("{1} bars of {0} are not collected", place.door(), k.1)) }
        let (v, m) = place.folder();
        let ser = Series::new(v, m, base, &k.1)?;
        Ok(One { place, base: base.into(), ser, tick, rows: vec![], seed: SEED_MS, files_to: i64::MAX, st: Stat::default(), auto: None, checks: Checks::new() })
    }
}
/// The last day in the engine file with both open and close (with either missing the engine skips the day). Missing or unreadable = long ago = fetch anew.
pub fn files_day(p: &std::path::Path) -> i64 { read_open_close(p).ok().and_then(|(r, _)| { let d = &r.iter().rev().find(|x| x.1 .0.is_finite() && x.1 .1.is_finite())?.0; Some(cal::day(d.get(0..4)?.parse().ok()?, d.get(5..7)?.parse().ok()?, d.get(8..10)?.parse().ok()?)) }).unwrap_or(i64::MIN) }
