//! OKX 무기한 강제 청산 기록 → data/liquidations/liq_YYYYMMDD.parquet. scripts/liquidation_collector.py 에서 옮김(웹소켓 대신 REST 만, 5분마다 전 종목). 연구 자료일 뿐 매매 신호가 아니다.
//! REST 는 최근 하루치를 준다 → 껐다 켜도 그 안이면 빈 곳이 안 생긴다. 넘겨 멈췄으면 빈 구간을 backfill_log.jsonl 에 적는다.
//! 거래소가 주는 것은 청산 주문마다 그때까지의 마지막 체결 하나다(물어본 때에 따라 다른 체결이 온다, 12-26 실측) → 합계는 실제보다 적고, 옛 웹소켓 줄(src=ws)과 모두 겹치지는 않는다.
//! 열: ts(ms)·exchange·symbol·side(체결 방향 buy = 숏 청산)·pos_side(청산당한 쪽)·price(파산가)·qty(코인)·notional(USD)·src.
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
const BACK_MS: i64 = (24 * 60 - 10) * 60_000;      // REST 가 돌려주는 과거(12-26 실측 24시간)에서 10분 뺀 것
const OVERLAP_MS: i64 = 600_000;                    // 늦게 올라온 체결까지 — 겹친 줄은 붙일 때 빠진다
const GAP_MIN: i64 = 15;                            // 이보다 오래 멈췄으면 '끊긴 때'로 남긴다
const BATCH: usize = 25;
const PAGES: usize = 500;
const TELL_MS: i64 = 3 * 3_600_000;

pub fn cols() -> Vec<(String, char)> { [("ts", 'i'), ("exchange", 's'), ("symbol", 's'), ("side", 's'), ("pos_side", 's'), ("price", 'f'), ("qty", 'f'), ("notional", 'f'), ("src", 's')].map(|(n, k)| (n.into(), k)).into() }
/// 같은 체결인가 — 어디서 받았는지(src)만 다른 것은 같은 체결이다.
pub fn key(r: &Row) -> String { format!("{:?}", &r[..8]) }

/// 계약 크기: 종목 → ctVal(선형 = 계약당 코인, 인버스 = 계약당 USD).
pub fn contracts(v: &Value) -> HashMap<String, f64> { v["data"].as_array().into_iter().flatten().filter_map(|d| Some((d["instId"].as_str()?.to_string(), num(&d["ctVal"]).filter(|x| *x > 0.0)?))).collect() }
pub fn instruments(get: Many) -> Res<HashMap<String, f64>> {
    let g = get(&[format!("{REST}instruments?instType=SWAP")]).pop().ok_or("no answer")?;
    let v = serde_json::from_str::<Value>(&g.1).unwrap_or(Value::Null);      // JSON 이 아니면 아래에서 본문과 함께 오류가 된다
    let (m, all) = (contracts(&v), v["data"].as_array().map_or(0, Vec::len));
    if m.len() < all { eprintln!("OKX symbol list: {} symbols without a name or contract size cannot be collected", all - m.len()) }
    if g.0 == 200 && v["code"] == "0" && !m.is_empty() { Ok(m) } else { Err(format!("OKX symbol list: HTTP {} {}", g.0, g.1.chars().take(200).collect::<String>())) }
}

/// 답 하나의 청산들과, 값이 이상하거나 계약 크기를 몰라 못 적은 수.
pub fn parse(data: &Value, ct: &HashMap<String, f64>) -> (Vec<Row>, usize) {
    let (mut out, mut odd) = (vec![], 0);
    for it in data.as_array().into_iter().flatten() {
        let inst = it["instId"].as_str().unwrap_or("");
        let cv = ct.get(inst).copied().unwrap_or(0.0);
        for d in it["details"].as_array().into_iter().flatten() {
            let (Some(sz), Some(px), Some(ts)) = (num(&d["sz"]).filter(|x| *x > 0.0), num(&d["bkPx"]).filter(|x| *x > 0.0), num(&d["ts"]).filter(|x| *x > 0.0 && cv > 0.0)) else { odd += 1; continue };
            let (qty, usd) = if inst.ends_with("-USD-SWAP") { (sz * cv / px, sz * cv) } else { (sz * cv, sz * cv * px) };      // 인버스는 이미 USD — 가격을 다시 곱하지 않는다(#517)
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
    /// 멈춘 곳부터 잇는다: 마지막으로 살아 있던 분, 못 받고 있던 종목은 상태 파일의 behind.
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

    /// 전 종목을 한 바퀴. 받은 줄을 적은 다음에 '여기까지 받음'을 옮긴다.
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
                if page.is_empty() && (odd >= 100 || odd > 0 && a.after.is_none()) { out.failed.push(a.fam); continue }      // 모두 이상함 = 청산이 없던 것이 아니다. 다음 바퀴에 다시(뒤쪽의 끝자락 몇 줄은 위에 남긴 것으로 끝)
                let Some(oldest) = page.iter().map(ts).min() else { continue };
                rows.extend(page.into_iter().filter(|r| ts(r) >= a.from));
                // after 는 그 시각보다 앞의 것만 준다 → 1을 더해, 쪽이 끊긴 그 밀리초의 나머지까지. 더 나아가지 않으면 그 밀리초를 넘긴다
                let next = if a.after == Some(oldest + 1) { oldest } else { oldest + 1 };
                if oldest <= a.from || a.after.is_some_and(|t| next >= t) { continue }
                a.pages += 1;
                if a.pages >= PAGES { eprintln!("{}: more than {PAGES} pages — the older part not received", a.fam); out.failed.push(a.fam); continue }
                (a.after, a.tries) = (Some(next), 0);
                todo.push_back(a);
            }
            if dead { out.failed.extend(todo.drain(..).map(|a| a.fam)) }      // 연결이 끊김 — 남은 수백 개를 하나씩 기다리지 않는다
            else if wait > 0.0 { rest(wait) }
        }
        rows.sort_by_key(ts);
        self.last = self.last.max(rows.last().map_or(0, ts));
        let (new, total) = append(&self.dir, "liq", &cols(), rows, &key)?;
        out.new = new;
        out.failed.sort();
        out.failed.dedup();
        self.done = was.into_iter().map(|(f, t)| { let t = if out.failed.contains(&f) { t.max(floor) } else { t0 }; (f, t) }).collect();
        self.start = t0;      // 이제부터 처음 보는 종목 = 새로 상장한 것
        self.note(t0, &out, &total)?;
        Ok(out)
    }

    /// 한 바퀴가 통째로 실패하면(종목 목록을 못 받음·디스크) note 까지 못 간다 — 세 시간 넘게 이어지면 여기서 알린다.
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
            let whole = std::fs::read(&p).map_or(true, |b| b.last().is_none_or(|c| *c == b'\n'));      // 쓰다 끊긴 끝 줄에 이어 붙이지 않는다
            std::fs::File::options().append(true).create(true).open(&p).and_then(|mut f| f.write_all(format!("{}{e}\n", if whole { "" } else { "\n" }).as_bytes())).map_err(|x| format!("{}: {x}", p.display()))?;
        }
        if s.failed.len() * 2 <= self.done.len() {      // 반 넘게 못 받았으면 살아 있던 것이 아니다
            mark(&self.dir, self.alive.filter(|_| gap.is_none()).map_or(min, |a| a + 1), min)?;
            self.alive = Some(min);
        }
        let behind: Map<String, Value> = s.failed.iter().map(|f| (f.clone(), json!(self.done[f]))).collect();
        let today = total.get(&day(t0)).copied().map_or_else(|| crate::daily::read(&self.dir.join(format!("liq_{}.parquet", day(t0))), &cols()).map(|r| r.len()), Ok)?;
        let worst = s.failed.iter().map(|f| self.done[f]).min();
        if let Some(w) = worst.filter(|w| t0 - w > TELL_MS && t0 - self.told > 4 * TELL_MS) {      // 하루가 지나면 영영 못 받는다 → 그 전에 알린다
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
