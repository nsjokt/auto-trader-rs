//! Record of forced liquidations on OKX perpetuals → data/liquidations/liq_YYYYMMDD.parquet. Brought over from the old Python collector (REST only instead of a websocket, every symbol every 5 minutes). Research data, not a trading signal.
//! REST gives the last day → switched off and on again within that, no hole appears. After a longer stop the empty stretch is written to backfill_log.jsonl.
//! What the exchange gives per liquidation order is only its last fill so far (which one depends on when you ask, measured 12-26) → sums are lower than the truth, and not all old websocket rows (src=ws) overlap with these.
//! Columns: ts (ms), exchange, symbol, side (direction of the fill, buy = a short was liquidated), pos_side (the side liquidated), price (bankruptcy price), qty (coins), notional (USD), src.
use crate::daily::{append, day, last_alive, mark, Cell, Row};
use crate::web::{many, num, Many};
use crate::{alerts, replace, Res};
use at_runtime::live::{catch_signals, STOP};
use at_runtime::{ledger::now_s, replay::iso_utc};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

const REST: &str = "https://www.okx.com/api/v5/public/";
const EVERY_S: f64 = 300.0;
const BACK_MS: i64 = (24 * 60 - 10) * 60_000;      // what REST goes back (24 hours, measured 12-26) less 10 minutes
const OVERLAP_MS: i64 = 600_000;                    // to catch fills posted late — duplicates drop out when appending
const GAP_MIN: i64 = 15;                            // a stop longer than this is recorded as a gap
const BATCH: usize = 25;
const PAGES: usize = 500;
const TELL_MS: i64 = 3 * 3_600_000;

pub fn cols() -> Vec<(String, char)> { [("ts", 'i'), ("exchange", 's'), ("symbol", 's'), ("side", 's'), ("pos_side", 's'), ("price", 'f'), ("qty", 'f'), ("notional", 'f'), ("src", 's')].map(|(n, k)| (n.into(), k)).into() }
/// Is it the same fill? One that differs only in where it came from (src) is the same.
pub fn key(r: &Row) -> String { format!("{:?}", &r[..8]) }

/// Contract size: symbol → ctVal (linear = coins per contract, inverse = USD per contract).
pub fn contracts(v: &Value) -> HashMap<String, f64> { v["data"].as_array().into_iter().flatten().filter_map(|d| Some((d["instId"].as_str()?.to_string(), num(&d["ctVal"]).filter(|x| *x > 0.0)?))).collect() }
pub fn instruments(get: Many) -> Res<HashMap<String, f64>> {
    let g = get(&[format!("{REST}instruments?instType=SWAP")]).pop().ok_or("no answer")?;
    let v = serde_json::from_str::<Value>(&g.1).unwrap_or(Value::Null);      // not JSON = an error below, with the body
    let (m, all) = (contracts(&v), v["data"].as_array().map_or(0, Vec::len));
    if m.len() < all { eprintln!("OKX symbol list: {} symbols without a name or contract size cannot be collected", all - m.len()) }
    if g.0 == 200 && v["code"] == "0" && !m.is_empty() { Ok(m) } else { Err(format!("OKX symbol list: HTTP {} {}", g.0, g.1.chars().take(200).collect::<String>())) }
}

/// The liquidations of one answer, and how many could not be written because a value was odd or the contract size unknown.
pub fn parse(data: &Value, ct: &HashMap<String, f64>) -> (Vec<Row>, usize) {
    let (mut out, mut odd) = (vec![], 0);
    for it in data.as_array().into_iter().flatten() {
        let inst = it["instId"].as_str().unwrap_or("");
        let cv = ct.get(inst).copied().unwrap_or(0.0);
        for d in it["details"].as_array().into_iter().flatten() {
            let (Some(sz), Some(px), Some(ts)) = (num(&d["sz"]).filter(|x| *x > 0.0), num(&d["bkPx"]).filter(|x| *x > 0.0), num(&d["ts"]).filter(|x| *x > 0.0 && cv > 0.0)) else { odd += 1; continue };
            let (qty, usd) = if inst.ends_with("-USD-SWAP") { (sz * cv / px, sz * cv) } else { (sz * cv, sz * cv * px) };      // inverse is already in USD — not multiplied by the price again (#517)
            let s = |v: &Value| Cell::S(v.as_str().unwrap_or("").into());
            out.push(vec![Cell::I(ts as i64), Cell::S("okx".into()), Cell::S(inst.replace("-SWAP", "").replace('-', "")), s(&d["side"]), s(&d["posSide"]), Cell::F(px), Cell::F(qty), Cell::F(usd), Cell::S("rest".into())]);
        }
    }
    (out, odd)
}
fn ts(r: &Row) -> i64 { if let Cell::I(t) = r[0] { t } else { 0 } }

struct Ask { fam: String, from: i64, after: Option<i64>, tries: u32, pages: usize }
pub struct Liq { dir: PathBuf, ct: HashMap<String, f64>, done: HashMap<String, i64>, start: i64, alive: Option<i64>, last: i64, told: i64 }
#[derive(Debug, Default)]
pub struct Swept { pub new: usize, pub failed: Vec<String>, pub lost: Option<(i64, i64)> }

impl Liq {
    /// Goes on from where it stopped: the last minute alive, and for symbols that were failing `behind` in the state file.
    pub fn open(dir: &Path, now_ms: i64) -> Liq {
        let p = dir.join("collector_status.json");
        let st = match std::fs::read(&p) { Ok(b) => serde_json::from_slice::<Value>(&b).map_err(|e| format!("{}: {e}", p.display())), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null), Err(e) => Err(format!("{}: {e}", p.display())) };
        let (alive, st, lost) = match (last_alive(dir), st) {
            (Ok(a), Ok(s)) => (a, s, false),
            (a, s) => { eprintln!("could not read how far it got — the whole day that can still be had is fetched again (double lines drop out): {:?} {:?}", a.as_ref().err(), s.as_ref().err()); (a.unwrap_or(None), s.unwrap_or(Value::Null), true) }
        };
        let start = if lost { now_ms - BACK_MS + OVERLAP_MS } else { alive.map_or(now_ms, |m| m * 60_000).min(now_ms) };
        Liq { dir: dir.into(), ct: HashMap::new(), done: st["behind"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_i64()?))).collect(), start, alive, last: st["last_event_ts"].as_i64().unwrap_or(0), told: 0 }
    }

    /// Once round every symbol. 'Fetched up to here' moves only after the rows are written.
    pub fn sweep(&mut self, now: &dyn Fn() -> i64, get: Many, rest: &dyn Fn(f64), stop: &dyn Fn() -> bool) -> Res<Swept> {
        match instruments(get) { Ok(m) => self.ct = m, Err(e) if self.ct.is_empty() => return Err(e), Err(e) => eprintln!("{e} — going on with the previous list") }
        let (t0, mut out, mut rows) = (now(), Swept::default(), vec![]);
        let floor = t0 - BACK_MS;
        let mut fams: Vec<String> = self.ct.keys().filter_map(|k| k.strip_suffix("-SWAP").map(String::from)).collect();
        fams.sort();
        let was: HashMap<String, i64> = fams.iter().map(|f| (f.clone(), *self.done.get(f).unwrap_or(&self.start))).collect();
        if let Some(old) = was.values().min().filter(|t| **t < floor) { out.lost = Some((*old, floor)) }
        let mut todo: VecDeque<Ask> = fams.iter().map(|f| Ask { fam: f.clone(), from: (was[f] - OVERLAP_MS).max(floor), after: None, tries: 0, pages: 0 }).collect();
        while !todo.is_empty() {
            if stop() { return Err("given up".into()) }
            let turn: Vec<Ask> = todo.drain(..todo.len().min(BATCH)).collect();
            let got = get(&turn.iter().map(|a| format!("{REST}liquidation-orders?instType=SWAP&state=filled&limit=100&instFamily={}{}", a.fam, a.after.map_or(String::new(), |t| format!("&after={t}")))).collect::<Vec<_>>());
            let (dead, mut wait) = (got.iter().all(|g| g.0 == 0), 0f64);
            for (mut a, (code, body, after)) in turn.into_iter().zip(got) {
                let v = serde_json::from_str::<Value>(&body).unwrap_or(Value::Null);
                if code != 200 || v["code"] != "0" || !v["data"].is_array() {
                    if code == 429 || v["code"] == "50011" { wait = wait.max(after.unwrap_or(5.0)) } else { wait = wait.max(1.0) }
                    a.tries += 1;
                    if a.tries < 3 { todo.push_back(a) } else { out.failed.push(a.fam) }
                    continue
                }
                let (page, odd) = parse(&v["data"], &self.ct);
                if odd > 0 { eprintln!("{}: {odd} liquidations with odd values could not be written — {}", a.fam, body.chars().take(200).collect::<String>()) }
                if page.is_empty() && (odd >= 100 || odd > 0 && a.after.is_none()) { out.failed.push(a.fam); continue }      // all of them odd does not mean there were no liquidations. Again next round (a few odd rows at the far end are settled by what was noted above)
                let Some(oldest) = page.iter().map(ts).min() else { continue };
                rows.extend(page.into_iter().filter(|r| ts(r) >= a.from));
                // `after` gives only what is before that time → add 1 to get the rest of the millisecond where the page broke off. If that gets no further, step past that millisecond
                let next = if a.after == Some(oldest + 1) { oldest } else { oldest + 1 };
                if oldest <= a.from || a.after.is_some_and(|t| next >= t) { continue }
                a.pages += 1;
                if a.pages >= PAGES { eprintln!("{}: more than {PAGES} pages — the older part not received", a.fam); out.failed.push(a.fam); continue }
                (a.after, a.tries) = (Some(next), 0);
                todo.push_back(a);
            }
            if dead { out.failed.extend(todo.drain(..).map(|a| a.fam)) }      // connection lost — do not wait for the remaining hundreds one by one
            else if wait > 0.0 { rest(wait) }
        }
        rows.sort_by_key(ts);
        self.last = self.last.max(rows.last().map_or(0, ts));
        let (new, total) = append(&self.dir, "liq", &cols(), rows, &key)?;
        out.new = new;
        out.failed.sort();
        out.failed.dedup();
        self.done = was.into_iter().map(|(f, t)| { let t = if out.failed.contains(&f) { t.max(floor) } else { t0 }; (f, t) }).collect();
        self.start = t0;      // a symbol first seen from here on = newly listed
        self.note(t0, &out, &total)?;
        Ok(out)
    }

    /// When a whole round fails (no symbol list, disk) it never gets to note — if that lasts over three hours, it is told here.
    pub fn stuck(&mut self, now: i64, why: &str) -> Res<()> {
        if now - self.start <= TELL_MS || now - self.told <= 4 * TELL_MS { return Ok(()) }
        alerts::put(&self.dir.with_file_name("alert_outbox"), now as f64 / 1e3, "liqcollector", "error", &format!("liquidation record: no full round for {:.0} hours — after 24 hours that span can no longer be fetched: {why}", (now - self.start) as f64 / 3.6e6))?;
        self.told = now;
        Ok(())
    }

    fn note(&mut self, t0: i64, s: &Swept, total: &std::collections::BTreeMap<String, usize>) -> Res<()> {
        let (min, iso) = (t0.div_euclid(60_000), |ms: i64| iso_utc(ms * 1000));
        let gap = self.alive.filter(|a| min - a > GAP_MIN);
        if gap.is_some() || s.lost.is_some() {
            let mut e = json!({"since": iso(gap.map_or(t0, |a| a * 60_000)), "until": iso(t0), "rows": s.new, "failed": s.failed, "ok": s.failed.is_empty() && s.lost.is_none()});
            if let Some((a, b)) = s.lost { e["lost"] = json!([iso(a), iso(b)]); eprintln!("gap: {} ~ {} — the exchange gives nothing older than a day", iso(a), iso(b)) }
            let p = self.dir.join("backfill_log.jsonl");
            let whole = std::fs::read(&p).map_or(true, |b| b.last().is_none_or(|c| *c == b'\n'));      // do not append to a last line cut off in mid-write
            std::fs::File::options().append(true).create(true).open(&p).and_then(|mut f| f.write_all(format!("{}{e}\n", if whole { "" } else { "\n" }).as_bytes())).map_err(|x| format!("{}: {x}", p.display()))?;
        }
        if s.failed.len() * 2 <= self.done.len() {      // with more than half missing it was not alive
            mark(&self.dir, self.alive.filter(|_| gap.is_none()).map_or(min, |a| a + 1), min)?;
            self.alive = Some(min);
        }
        let behind: Map<String, Value> = s.failed.iter().map(|f| (f.clone(), json!(self.done[f]))).collect();
        let today = total.get(&day(t0)).copied().map_or_else(|| crate::daily::read(&self.dir.join(format!("liq_{}.parquet", day(t0))), &cols()).map(|r| r.len()), Ok)?;
        let worst = s.failed.iter().map(|f| self.done[f]).min();
        if let Some(w) = worst.filter(|w| t0 - w > TELL_MS && t0 - self.told > 4 * TELL_MS) {      // after a day it can never be had → tell before that
            alerts::put(&self.dir.with_file_name("alert_outbox"), t0 as f64 / 1e3, "liqcollector", "error", &format!("liquidation record: {} symbols cannot be fetched for {:.0} hours — after 24 hours that span can no longer be fetched", behind.len(), (t0 - w) as f64 / 3.6e6))?;
            self.told = t0;
        }
        replace(&self.dir.join("collector_status.json"), &json!({"last_event_ts": self.last, "total_today": today, "updated": iso(t0), "behind": behind}).to_string())
    }
}

pub fn run(dir: &Path) -> Res<()> {
    catch_signals();
    let now = || (now_s() * 1e3) as i64;
    let stop = || STOP.load(Ordering::SeqCst);
    let nap = |s: f64| { let end = now_s() + s; while now_s() < end && !stop() { std::thread::sleep(Duration::from_millis(200)) } };
    let mut l = Liq::open(dir, now());
    eprintln!("liquidation record starts: from {}", iso_utc(l.start * 1000));
    while !stop() {
        let t = now_s();
        match l.sweep(&now, &|u| many(u, 10, 20), &nap, &stop) {
            Ok(s) => eprintln!("{} new lines {} · symbols missing {}{} · {:.0} s", &iso_utc((t * 1e6) as i64)[..19], s.new, s.failed.len(), if s.failed.is_empty() { String::new() } else { format!("({})", s.failed.iter().take(5).cloned().collect::<Vec<_>>().join(",")) }, now_s() - t),
            Err(e) => if !stop() { eprintln!("a round failed: {e}"); if let Err(x) = l.stuck(now(), &e) { eprintln!("the alert could not be left either: {x}") } },
        }
        nap(EVERY_S - (now_s() - t));
    }
    Ok(())
}
