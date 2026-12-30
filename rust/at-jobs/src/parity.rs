//! 전략 대조 감시 — 봉이 새로 닫힌 엔진마다 모의매매 원장과 같은 엔진의 재생(at-bot replay)을 견준다. scripts/parity_watch.py · core/parity/ 에서 옮김.
//! 결과 = results/parity/<엔진>.json · history.jsonl · state.json(화면이 읽는 모양 그대로), 새 불일치·해소·실패는 알림 보관함으로.
//! 늘 SINCE 부터 전체를 견준다 → 작업이 밀리거나 죽어도 다음 한 번으로 따라잡는다.
use crate::ledger::js::{self, J};
use crate::replay_data::Src;
use crate::{alerts, obj, Res};
use at_engines::registry::{self, Feed};
use at_data::venue::us as cal;
use at_runtime::data::read_cols;
use at_runtime::replay::{iso_naive, iso_utc, parse_iso};
use rusqlite::{Connection, OpenFlags, Row};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

const S: i64 = 1_000_000;
const DAY: i64 = 86_400;
const SINCE: &str = "2026-11-21T00:00:00";
/// 재생은 여기부터 예열한다 — 짧으면 자본 경로가 달라 크기가 바뀐다. shortcut: 고정 날짜라 재생이 날마다 길어진다, 1년 뒤 다시 잰다.
const WARMUP: &str = "2026-01-01T00:00:00";
/// 봉 마감 뒤 봇의 판단·청산이 끝날 여유.
const SETTLE: i64 = 600;
const BAD: [&str; 3] = ["exit_differs", "paper_only", "replay_only"];
const WAIT_ALERT_AT: i64 = 3;
/// 봇 기록이 이보다 오래 비면 봇이 멈춰 있던 것(기록은 1분 또는 5분마다 남는다).
const DOWN_GAP: i64 = 900;

/// 시각 = UTC 마이크로초. closed 없음 = 열린 포지션.
#[derive(Clone, Debug, PartialEq)]
pub struct Trade { pub engine: String, pub symbol: String, pub opened: i64, pub closed: Option<i64>, pub size: f64, pub pnl: Option<f64> }
#[derive(Clone, Debug, PartialEq)]
pub struct Item { pub kind: &'static str, pub engine: String, pub symbol: String, pub bar: String, pub paper: Option<Trade>, pub replay: Option<Trade>, pub note: String }
#[derive(Clone, Debug, PartialEq)]
pub struct Eng { pub name: String, pub strategy: String, pub bar: i64, pub aux: Option<Aux> }
/// 주식 엔진 — 원장이 아니라 지갑 파일을 견준다.
#[derive(Clone, Debug, PartialEq)]
pub struct Aux { pub state: String, pub status: String, pub calendar: String }

/// 자료를 어디부터 받나(µs). A listing-event engine: only the listings inside the comparison window (재생은 자료가 있는 상장을 모두 매매한다 → 옛 상장까지 받으면 그 손익만큼 자본이 달라져 거래 크기가 바뀐다). 앞 열흘은 받는 쪽이 더 본다.
pub fn fetch_from(strategy: &str) -> i64 { parse_iso(if feed(strategy).is_some_and(Feed::listings) { SINCE } else { WARMUP }).unwrap() }
/// An engine whose judgement settings changed is compared from that deploy (the registration's `since`) — earlier trades used the old settings.
pub fn since(engine: &str) -> i64 { registry::strategies().iter().flat_map(|s| s.since).filter(|c| engine.starts_with(c.0)).map(|c| c.1).chain([SINCE]).map(|t| parse_iso(t).unwrap()).max().unwrap() }
fn feed(strategy: &str) -> Option<Feed> { registry::find(strategy).and_then(|s| s.feed) }
/// Enters many times a day → compared by date.
fn continuous(strategy: &str) -> bool { registry::find(strategy).is_some_and(|s| s.continuous) }

fn seconds(iv: &str) -> i64 {
    let iv = iv.trim().to_lowercase();
    let unit = match iv.chars().last() { Some('m') => 60, Some('h') => 3600, Some('d') => DAY, Some('w') => 7 * DAY, _ => return 0 };
    iv[..iv.len() - 1].parse::<i64>().unwrap_or(0) * unit      // 0 = 모름 → run 이 실패로 알린다
}

// ── 대조 ──
/// 봉은 같은데 다른 거래인가. 봇과 재생은 자본이 달라 크기가 조금 다르다(12-27 실측 24건 0.77~1.24배, 수익률 차 2.3%p 까지) → 두 배·3%p 를 넘어야 다른 것으로 본다. 방향이 뒤집히면 수익률이 갈린다.
fn unlike(p: &Trade, r: &Trade) -> Option<String> {
    let k = p.size / r.size;
    if p.size > 0.0 && r.size > 0.0 && !(0.5..=2.0).contains(&k) { return Some(format!("size {k:.2}x")) }
    let of = |t: &Trade| t.pnl.filter(|_| t.size > 0.0).map(|x| x / t.size * 100.0);
    of(p).zip(of(r)).filter(|(a, b)| (a - b).abs() > 3.0).map(|(a, b)| format!("return {a:+.1}% against {b:+.1}%"))
}
/// 짝 = 같은 종목, 진입 봉 차이 1봉까지(날짜 단위면 같은 날만), 가까운 것부터 하나씩. 청산 봉이 1봉 넘게 다르거나 한쪽만 열려 있거나, 크기·수익률이 크게 다르면(note 에 적음) exit_differs.
/// blocks = 위험 한도가 진입을 막은 시각들(그 엔진 것) — 진입 봉 앞뒤 1봉이면 봇이 안 산 까닭이다.
pub fn compare(paper: &[Trade], replay: &[Trade], bar: i64, daily: bool, blocks: &[i64], since: i64) -> Vec<Item> {
    let (key, tol) = (|t: i64| t.div_euclid(bar * S), if daily { 0 } else { 1 });
    let keep = |v: &[Trade]| -> Vec<Trade> { v.iter().filter(|t| t.opened >= since).cloned().collect() };
    let (paper, replay) = (keep(paper), keep(replay));
    let mut near = vec![];
    for (i, p) in paper.iter().enumerate() { for (j, r) in replay.iter().enumerate() {
        let d = (key(p.opened) - key(r.opened)).abs();
        if p.engine == r.engine && p.symbol == r.symbol && d <= tol { near.push((d, i, j)) }
    } }
    near.sort_unstable();
    let (mut took_p, mut took_r) = (HashSet::new(), HashSet::new());
    let label = |t: &Trade| { let b = iso_utc(key(t.opened) * bar * S); if daily { b[..10].into() } else { b } };
    let item = |kind, p: Option<&Trade>, r: Option<&Trade>| { let t = p.or(r).unwrap(); Item { kind, engine: t.engine.clone(), symbol: t.symbol.clone(), bar: label(t), paper: p.cloned(), replay: r.cloned(), note: String::new() } };
    let mut out = vec![];
    for (_, i, j) in near {
        if took_p.contains(&i) || took_r.contains(&j) { continue }
        (took_p.insert(i), took_r.insert(j));
        let same = match (paper[i].closed, replay[j].closed) { (None, None) => true, (Some(a), Some(b)) => (key(a) - key(b)).abs() <= tol, _ => false };
        let mut x = item("match", Some(&paper[i]), Some(&replay[j]));
        if !same { x.kind = "exit_differs" } else if let Some(why) = unlike(&paper[i], &replay[j]) { (x.kind, x.note) = ("exit_differs", why) }
        out.push(x);
    }
    out.extend(paper.iter().enumerate().filter(|(i, _)| !took_p.contains(i)).map(|(_, p)| item("paper_only", Some(p), None)));
    out.extend(replay.iter().enumerate().filter(|(j, _)| !took_r.contains(j)).map(|(_, r)| item(if blocks.iter().any(|b| (key(*b) - key(r.opened)).abs() <= 1) { "risk_blocked" } else { "replay_only" }, None, Some(r))));
    out.sort_by(|a, b| (&a.engine, &a.symbol, &a.bar, a.kind).cmp(&(&b.engine, &b.symbol, &b.bar, b.kind)));
    out
}

/// 봇 기록(bot.log.1 + bot.log)의 시각이 비는 구간 = 봇이 멈춰 있던 때. 마지막 줄 뒤의 침묵은 판정하지 않는다. 파일이 없으면 넘어가고 못 읽으면 오류.
pub fn down(logs: &Path) -> Res<Vec<(i64, i64)>> {
    let mut t = vec![];
    for f in ["bot.log.1", "bot.log"] {
        let b = match std::fs::read(logs.join(f)) { Ok(b) => b, Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue, Err(e) => return Err(format!("{f}: {e}")) };
        t.extend(b.split(|c| *c == b'\n').filter_map(|l| std::str::from_utf8(l.get(..19)?).ok()).filter(|l| l.as_bytes()[10] == b' ').filter_map(|l| parse_iso(l).ok()));
    }
    t.sort_unstable();
    Ok(t.windows(2).filter(|w| w[1] - w[0] > DOWN_GAP * S).map(|w| (w[0], w[1])).collect())
}
/// 재생의 진입(청산이 다르면 청산) 때 봇이 멈춰 있었으면 전략의 불일치가 아니다.
pub fn mark_down(items: &mut [Item], gaps: &[(i64, i64)]) {
    for x in items {
        let at = match (x.kind, &x.replay) { ("replay_only", Some(r)) => Some(r.opened), ("exit_differs", Some(r)) if x.note.is_empty() => r.closed, _ => None };
        let Some((a, b)) = at.and_then(|t| gaps.iter().find(|g| (g.0..=g.1).contains(&t))) else { continue };
        let show = |t: i64| iso_naive(t)[5..16].replace('T', " ");
        (x.kind, x.note) = ("bot_down", format!("bot down {}~{} UTC", show(*a), show(*b)));
    }
}

/// 주식 엔진: 봇의 지갑과, 같은 일봉으로 첫날부터 다시 돌린 지갑 — 보유 종목과 거래(날짜·종목·방향)만. 주수·금액은 배당 조정으로 조금씩 달라진다.
pub fn compare_equity(name: &str, bot: &Value, again: &Value) -> Vec<Item> {
    let item = |kind, symbol: &str, bar: &str, note: &str| Item { kind, engine: name.into(), symbol: symbol.into(), bar: bar.into(), paper: None, replay: None, note: note.into() };
    let trades = |v: &Value| -> BTreeSet<[String; 3]> { v["trades"].as_array().into_iter().flatten().map(|t| ["date", "ticker", "side"].map(|k| t[k].as_str().unwrap_or("").to_string())).collect() };
    let held = |v: &Value| -> BTreeSet<String> { v["shares"].as_object().into_iter().flatten().filter(|x| x.1.as_f64() != Some(0.0)).map(|x| x.0.clone()).collect() };
    let one = |a: bool, b: bool| match (a, b) { (true, true) => "match", (true, false) => "paper_only", _ => "replay_only" };
    let (b, r, end) = (trades(bot), trades(again), bot["equity_curve"].as_array().and_then(|c| c.last()?[0].as_str()).unwrap_or(""));
    let mut out: Vec<Item> = b.union(&r).map(|t| item(one(b.contains(t), r.contains(t)), &t[1], &t[0], &t[2])).collect();
    let (b, r) = (held(bot), held(again));
    out.extend(b.symmetric_difference(&r).map(|t| item(one(b.contains(t), r.contains(t)), t, end, "different holdings")));
    out
}

// ── 알림 ──
/// 한 번 돈 결과 → (보낼 글, 새 상태). 첫 실행은 이미 있던 불일치를 기준선으로 삼고 한 줄만. 새 불일치와 그 해소는 한 번씩(이번에 견준 엔진만), 자료 늦음은 연속 세 번째에, 같은 실패는 다시 나을 때까지 한 번.
pub fn alerts(state: &J, ok: &BTreeMap<String, Vec<Item>>, waits: &[(String, bool)], errors: &BTreeMap<String, String>) -> (Vec<String>, J) {
    let set = |k: &str| -> BTreeSet<String> { state.get(k).map(|v| v.arr().iter().filter_map(|x| x.s().map(String::from)).collect()).unwrap_or_default() };
    let list = |s: &BTreeSet<String>| s.iter().cloned().collect::<Vec<_>>();
    let (mut seen, err_seen, mut msgs) = (set("seen"), set("error_seen"), vec![]);
    let bad: BTreeMap<String, &Item> = ok.values().flatten().filter(|i| BAD.contains(&i.kind)).map(|i| (format!("{}|{}|{}|{}", i.engine, i.symbol, i.bar, i.kind), i)).collect();
    if !state.get("baselined").is_some_and(J::truthy) {
        if !bad.is_empty() { msgs.push(format!("🧭 Strategy parity starts — baseline of {} (what already does not match, no single alerts)", bad.len())) }
        seen.clear();
    } else {
        for (_, i) in bad.iter().filter(|x| !seen.contains(x.0)) {
            msgs.push(format!("🔴 Strategy parity does not match: {} {} entry bar {} — {}", i.engine, i.symbol, i.bar, match i.kind { "exit_differs" if i.note.is_empty() => "exit differs", "exit_differs" => &i.note, "paper_only" => "traded by the bot only", _ => "traded by the replay only" }));
        }
        let gone = |k: &String| !bad.contains_key(k) && ok.contains_key(k.split('|').next().unwrap());
        msgs.extend(seen.iter().filter(|k| gone(k)).map(|k| format!("🟢 Resolved (parity does not match): {}", k.replace('|', " "))));
        seen.retain(|k| !gone(k));
    }
    seen.extend(bad.into_keys());
    let mut streak = state.get("wait_streak").cloned().unwrap_or(obj! {});
    for (e, waiting) in waits {
        let n = if *waiting { streak.get(e).and_then(J::i).unwrap_or(0) + 1 } else { 0 };
        streak.set(e, n);
        if n == WAIT_ALERT_AT { msgs.push(format!("⏳ {e}: the bar that just ended was missing {n} times in a row — check the data collection")) }
    }
    let now_err: BTreeSet<String> = errors.iter().map(|(k, v)| format!("{k}|{v}")).collect();
    msgs.extend(now_err.difference(&err_seen).map(|k| format!("⚠️ Strategy parity failed {}", k.replacen('|', ": ", 1))));
    (msgs, state.clone().with("seen", list(&seen)).with("wait_streak", streak).with("baselined", true).with("error_seen", list(&now_err)))
}

// ── 원장 ──
fn open(db: &Path) -> Res<Connection> {
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| format!("{}: {e}", db.display()))?;
    c.busy_timeout(Duration::from_secs(10)).map_err(|e| e.to_string())?;
    Ok(c)
}
/// 표가 없으면 None — 잠김 같은 다른 오류는 올린다(빈 목록으로 삼키면 대조가 조용히 빠진다).
fn rows<T>(c: &Connection, table: &str, cols: &str, f: impl FnMut(&Row) -> rusqlite::Result<T>) -> Res<Option<Vec<T>>> {
    let e = |x: rusqlite::Error| format!("{table}: {x}");
    if c.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?", [table], |r| r.get::<_, i64>(0)).map_err(e)? == 0 { return Ok(None) }
    let mut q = c.prepare(&format!("SELECT {cols} FROM {table}")).map_err(e)?;
    let got = q.query_map([], f).map_err(e)?.collect::<rusqlite::Result<Vec<T>>>().map_err(e)?;
    Ok(Some(got))
}
/// 견줄 엔진들: 켜져 있는 코인 엔진(engine_control) + 주식 엔진(deploy_roster).
pub fn roster(db: &Path) -> Res<Vec<Eng>> {
    let c = open(db)?;
    let mut out: Vec<Eng> = rows(&c, "engine_control", "engine_name, strategy_type, interval, effective_active", |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<i64>>(3)?)))?
        .ok_or("no table engine_control")?.into_iter().filter(|r| r.3.unwrap_or(0) != 0)
        .map(|(name, st, iv, _)| { let strategy = st.unwrap_or_default(); Eng { bar: if continuous(&strategy) { DAY } else { seconds(&iv.unwrap_or_default()) }, name, strategy, aux: None } }).collect();
    let s = |r: &Row, i| -> rusqlite::Result<String> { Ok(r.get::<_, Option<String>>(i)?.unwrap_or_default()) };
    out.extend(rows(&c, "deploy_roster", "engine_name, strategy, aux, status, state_path, interval, calendar", |r| Ok((r.get::<_, Option<i64>>(2)?.unwrap_or(0) != 0, Eng { name: s(r, 0)?, strategy: s(r, 1)?, bar: seconds(r.get::<_, Option<String>>(5)?.as_deref().unwrap_or("1d")), aux: Some(Aux { status: s(r, 3)?, state: s(r, 4)?, calendar: s(r, 6)? }) })))?
        .unwrap_or_default().into_iter().filter(|x| x.0).map(|x| x.1));
    Ok(out)
}
/// 원장의 거래와 열린 포지션(SINCE 뒤에 들어간 것), 위험 한도가 막은 기록 (엔진, 시각).
pub fn paper(db: &Path) -> Res<(Vec<Trade>, Vec<(String, i64)>)> {
    let c = open(db)?;
    type Raw = (String, String, f64, Option<f64>, String, Option<String>);
    let raw = |r: &Row| -> rusqlite::Result<Raw> { Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)) };
    let mut all: Vec<Raw> = rows(&c, "trades", "engine, symbol, size_usd, pnl_usd, opened_at, closed_at", raw)?.ok_or("no table trades")?;
    all.extend(rows(&c, "open_positions", "engine, symbol, size_usd, NULL, opened_at, NULL", raw)?.ok_or("no table open_positions")?);
    let from = parse_iso(SINCE)?;
    let mut out = vec![];
    for (engine, symbol, size, pnl, o, z) in all {
        let t = Trade { engine, symbol, size, pnl, opened: at(&o)?, closed: z.map(|z| at(&z)).transpose()? };
        if t.opened >= from { out.push(t) }
    }
    let b = rows(&c, "risk_blocks", "engine, blocked_at", |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.unwrap_or_default();
    Ok((out, b.into_iter().map(|(e, t)| Ok((e, at(&t)?))).collect::<Res<Vec<_>>>()?.into_iter().filter(|x| x.1 >= from).collect()))
}
/// 원장의 시각 글자(구분자 T 또는 빈칸, 시간대 없으면 UTC).
fn at(s: &str) -> Res<i64> { parse_iso(s.strip_suffix('Z').unwrap_or(s)) }

// ── 봉·자료 ──
/// 지금 끝난 봉의 번호. 코인 = 마감 + SETTLE 뒤에 넘어간다, 주식 = 가장 최근에 끝난 정규장(마감 30분 뒤)의 시각. 봉 길이를 모르면 None.
pub fn bar_no(e: &Eng, now: i64) -> Option<i64> {
    let s = now.div_euclid(S);
    match &e.aux {
        _ if e.bar <= 0 => None,
        Some(a) if a.status == "ok" && a.calendar == "US" => cal::session(cal::last_done(now / 1000)).map(|x| (x.1 + 30 * 60_000) / 1000),
        _ => Some((s - SETTLE).div_euclid(e.bar)),
    }
}
/// 재생이 읽는 봉 파일(자료 폴더 기준)과 봉 길이(초). Listing-event bars are 1-minute and are checked when the spec is made.
fn files(cfg: &Value, strategy: &str) -> Vec<(String, i64)> {
    let st = registry::find(strategy);
    let s = &cfg[st.map_or(strategy, |x| x.section())];
    let coins: BTreeSet<&str> = ["coins", "watchlist"].iter().flat_map(|k| s[k].as_array().into_iter().flatten()).chain([&s["regime_coin"]]).filter_map(Value::as_str).collect();
    coins.into_iter().flat_map(|c| match st.and_then(|x| x.feed) {
        Some(Feed::Spot { .. }) => vec![(format!("ohlcv/{c}USDT_1d.parquet"), DAY)],
        Some(Feed::Perp) => vec![(format!("futures/{c}USDT_1h_fut.parquet"), 3600)],
        Some(Feed::Okx) => vec![(format!("ohlcv/OKX_{c}_USDT_SWAP_2H.parquet"), 7200)],
        Some(Feed::KrwPair) => vec![(format!("ohlcv/{c}_KRW_1h_upbit.parquet"), 3600), (format!("ohlcv/{c}USDT_1h.parquet"), 3600)],
        _ => vec![],      // symbols from listing notices · not replayed
    }).collect()
}
/// 방금 끝난 봉이 없는 파일들 — 낡은 자료로도 재생은 돌아 '봇만 거래'로 보인다. 마지막 봉이 닫히기 전에 저장된 것도 낡음. 견주기 시작 전에 끊긴 파일(상장 폐지)과 없는 파일(재생이 멈춘다)은 빼고.
pub fn stale(data: &Path, files: &[(String, i64)], now: i64) -> Res<Vec<String>> {
    let (mut out, from) = (vec![], parse_iso(SINCE)? / S);
    for (f, bar) in files {
        let p = data.join(f);
        let m = match p.metadata() { Ok(m) => m, Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue, Err(e) => return Err(format!("{}: {e}", p.display())) };
        let Some(end) = read_cols(&p, &["open_time"])?.remove(0).i()?.into_iter().max().map(|t| t / 1_000_000_000) else { continue };
        let last = (now.div_euclid(S).div_euclid(*bar) - 1) * bar;
        let saved = m.modified().map_err(|e| format!("{}: {e}", p.display()))?.duration_since(std::time::UNIX_EPOCH).map_err(|e| format!("{}: {e}", p.display()))?.as_secs() as i64;
        if end >= from && (end < last || end == last && saved < last + bar) { out.push(p.file_name().unwrap().to_string_lossy().into_owned()) }
    }
    out.sort();
    Ok(out)
}

// ── 한 번 ──
/// 바깥 일 셋: 자료 받기(못 받은 것) · 전략 재생(거래) · 주식 재생(지갑). 시험은 가짜로.
pub struct Watch<'a> {
    pub root: &'a Path, pub data: &'a Path, pub cfg: &'a Value, pub now: i64,
    pub fetch: &'a dyn Fn(&str) -> Vec<String>,
    pub replay: &'a dyn Fn(&str) -> Res<Vec<Trade>>,
    pub equity: &'a dyn Fn(&Eng, &Value) -> Res<Value>,
    pub send: &'a dyn Fn(&str) -> Res<()>,
}
enum Got { Ok(Vec<Item>, Vec<Trade>), Wait(String), Error(String), Unsupported }

impl Watch<'_> {
    fn out(&self) -> PathBuf { self.root.join("results/parity") }

    fn strategy(&self, s: &str, engines: &[&Eng], paper: &[Trade], blocks: &[(String, i64)], gaps: &[(i64, i64)]) -> Vec<(String, Got)> {
        // 접는 중(drain_only)인 주식 엔진: 봇은 다 팔았고 재생은 전략 그대로 들고 있다 — 견주면 거짓 불일치
        if engines[0].aux.is_some() && self.cfg["equity"][s]["drain_only"] == true { return engines.iter().map(|e| (e.name.clone(), Got::Unsupported)).collect() }
        if engines[0].aux.is_some() { return engines.iter().map(|e| (e.name.clone(), self.stock(e).map_or_else(Got::Error, |i| Got::Ok(i, vec![])))).collect() }
        let all = |f: &dyn Fn() -> Got| engines.iter().map(|e| (e.name.clone(), f())).collect();
        if feed(s).is_none() { return all(&|| Got::Unsupported) }      // no replay data: stock engines, manual, unknown names
        let bad = (self.fetch)(s);
        if !bad.is_empty() { return all(&|| Got::Wait(format!("data not received: {}", bad.join(" · ")).chars().take(300).collect())) }      // a replay on incomplete data is no comparison
        let rep = match stale(self.data, &files(self.cfg, s), self.now) {
            Ok(old) if !old.is_empty() => return all(&|| Got::Wait(format!("the bar that just ended is missing: {}", old.join(", ")))),
            Err(e) => Err(e),
            _ => (self.replay)(s),
        };
        let rep = match rep { Ok(r) => r, Err(e) => return all(&|| Got::Error(e.chars().take(300).collect())) };
        engines.iter().map(|e| {
            let mine = |v: &[Trade]| -> Vec<Trade> { v.iter().filter(|t| t.engine == e.name).cloned().collect() };
            let (daily, from, r) = (continuous(s), since(&e.name), mine(&rep));
            let b: Vec<i64> = blocks.iter().filter(|b| b.0 == e.name && !daily).map(|b| b.1).collect();
            let mut items = compare(&mine(paper), &r, e.bar, daily, &b, from);
            mark_down(&mut items, gaps);
            (e.name.clone(), Got::Ok(items, r.into_iter().filter(|t| t.opened >= from).collect()))
        }).collect()
    }
    fn stock(&self, e: &Eng) -> Res<Vec<Item>> {
        let a = e.aux.as_ref().unwrap();
        if a.status != "ok" || a.state.is_empty() { return Err(format!("the engine did not start ({}) — look at the rustbot log", a.status)) }      // so that it does not look like '0 differences = fine'
        if a.calendar != "US" || e.bar != DAY { return Err(format!("only daily US engines are compared (calendar {}, bar {} s)", a.calendar, e.bar)) }
        let p = self.root.join(&a.state);
        if !p.exists() { return Ok(vec![]) }      // 첫 하루가 아직 안 지났다
        let bot = at_engines::spec::read_json(&p)?;
        if bot["equity_curve"].as_array().ok_or_else(|| format!("{}: no equity_curve", a.state))?.is_empty() { return Ok(vec![]) }      // the first day is not over yet
        Ok(compare_equity(&e.name, &bot, &(self.equity)(e, &bot)?))
    }

    /// 봉이 새로 닫힌 엔진들을 견주고 (엔진, 상태)들을 돌려준다. force = 그 전략은 봉과 상관없이.
    pub fn run(&self, engines: &[Eng], db: &Path, force: Option<&str>) -> Res<Vec<(String, &'static str)>> {
        let path = self.out().join("state.json");
        let mut state = match std::fs::read_to_string(&path) { Ok(t) => js::parse(&t).map_err(|e| format!("{}: {e}", path.display()))?, Err(e) if e.kind() == std::io::ErrorKind::NotFound => obj! {}, Err(e) => return Err(format!("{}: {e}", path.display())) };
        let (first, last) = (!state.get("baselined").is_some_and(J::truthy), state.get("last_bar").cloned().unwrap_or(obj! {}));
        let mut due: Vec<(&str, Vec<&Eng>)> = vec![];
        let lost: Vec<_> = engines.iter().filter(|e| e.bar <= 0).map(|e| (e.strategy.clone(), format!("the bar length of {} is unknown — cannot be compared", e.name))).collect();
        for e in engines {
            let new = bar_no(e, self.now).is_some_and(|b| first || last.get(&e.name).and_then(J::i) != Some(b));
            if !new && force != Some(&e.strategy) { continue }
            match due.iter_mut().find(|d| d.0 == e.strategy) { Some(d) => d.1.push(e), None => due.push((&e.strategy, vec![e])) }
        }
        state.set("last_run", iso_utc(self.now));      // 살아 있다는 표시 — 재생이 길어 먼저 적는다
        write(&path, &state)?;
        if due.is_empty() { return if lost.is_empty() { Ok(vec![]) } else { Err(lost.into_iter().map(|x| x.1).collect::<Vec<_>>().join(" · ")) } }
        let ((paper, blocks), gaps) = (paper(db)?, down(&self.root.join("logs"))?);
        let mut bars = last;
        let (mut ok, mut waits, mut errors, mut done, mut history) = (BTreeMap::new(), vec![], BTreeMap::from_iter(lost), vec![], String::new());
        for (s, es) in due {
            for (e, (name, got)) in es.iter().zip(self.strategy(s, &es, &paper, &blocks, &gaps)) {
                let (status, error, items, rep) = match got {
                    Got::Ok(i, r) => ("ok", None, i, r), Got::Unsupported => ("unsupported", None, vec![], vec![]),
                    Got::Wait(w) => ("data_wait", Some(w), vec![], vec![]), Got::Error(w) => ("error", Some(w), vec![], vec![]),
                };
                let mut counts = obj! {};
                for i in &items { counts.set(i.kind, counts.get(i.kind).and_then(J::i).unwrap_or(0) + 1) }
                let when = |t: i64| iso_utc(t).replace('T', " ");
                let trade = |t: &Trade| obj! { "engine" => t.engine.clone(), "symbol" => t.symbol.clone(), "opened_at" => when(t.opened), "closed_at" => t.closed.map(when), "size_usd" => t.size, "pnl_usd" => t.pnl };
                let r = obj! {
                    "strategy" => s, "checked_at" => iso_utc(self.now),
                    "items" => items.iter().map(|i| obj! { "kind" => i.kind, "engine" => i.engine.clone(), "symbol" => i.symbol.clone(), "entry_bar" => i.bar.clone(), "paper" => i.paper.as_ref().map(trade), "replay" => i.replay.as_ref().map(trade), "note" => i.note.clone() }).collect::<Vec<_>>(),
                    "replay_trades" => rep.iter().map(|t| obj! { "symbol" => t.symbol.clone(), "opened_at" => when(t.opened), "closed_at" => t.closed.map(when), "pnl_usd" => t.pnl }).collect::<Vec<_>>(),
                    "error" => error.clone(), "engine" => name.clone(), "status" => status, "counts" => counts.clone(), "bar_seconds" => e.bar, "calendar" => e.aux.is_some(),
                };
                write(&self.out().join(format!("{name}.json")), &r)?;
                history += &(obj! { "engine" => name.clone(), "checked_at" => iso_utc(self.now), "status" => status, "counts" => counts }.dumps() + "\n");
                if let Some(b) = bar_no(e, self.now).filter(|_| status != "data_wait") { bars.set(&name, b) }      // 기다림 = 다음 회차에 다시
                waits.push((name.clone(), status == "data_wait"));
                if let ("error", Some(w)) = (status, error) { errors.insert(s.to_string(), w); }
                if status == "ok" { ok.insert(name.clone(), items); }
                done.push((name, status));
            }
        }
        let h = self.out().join("history.jsonl");
        std::fs::OpenOptions::new().create(true).append(true).open(&h).and_then(|mut f| f.write_all(history.as_bytes())).map_err(|e| format!("{}: {e}", h.display()))?;
        let (msgs, state) = alerts(&state, &ok, &waits, &errors);
        let sent: Vec<String> = msgs.iter().filter_map(|m| (self.send)(m).err()).collect();      // 보관함에 적은 뒤에 '알렸다'를 적는다 — 사이에 죽으면 한 번 더 간다(사라지는 것보다 낫다)
        write(&path, &state.with("last_bar", bars))?;
        if sent.is_empty() { Ok(done) } else { Err(format!("could not leave the alert: {}", sent.join(" · "))) }
    }
}
fn write(p: &Path, x: &J) -> Res<()> {
    let (e, tmp) = (|e: std::io::Error| format!("{}: {e}", p.display()), PathBuf::from(format!("{}.tmp", p.display())));
    std::fs::create_dir_all(p.parent().unwrap()).map_err(e)?;
    std::fs::write(&tmp, x.indented()).and_then(|_| std::fs::rename(&tmp, p)).map_err(e)
}

// ── 재생(at-bot) ──
/// 재생을 부르는 쪽: 실행 파일과 자료 폴더, 그 자료 폴더의 시세 저장소.
pub struct Bot<'a> { pub bin: &'a str, pub data: &'a Path, pub tmp: &'a Path }
impl Bot<'_> {
    fn call(&self, mode: &str, args: &[(&str, String)]) -> Res<()> {
        let mut c = std::process::Command::new(self.bin);
        c.arg(mode);
        for (k, v) in args { c.arg(format!("--{k}")).arg(v); }
        let o = c.output().map_err(|e| format!("{}: {e}", self.bin))?;
        if o.status.success() { return Ok(()) }
        let err = String::from_utf8_lossy(&o.stderr);
        let l: Vec<&str> = err.lines().collect();
        Err(format!("the replay failed: {}", l[l.len().saturating_sub(5)..].join("\n")))
    }
    fn specs(&self, cfg: &Value, strategy: &str, start: i64, end: i64) -> Res<Vec<Value>> {
        let (c, out) = (self.tmp.join("config.json"), self.tmp.join("spec.json"));
        std::fs::write(&c, cfg.to_string()).map_err(|e| e.to_string())?;
        self.call("spec", &[("config", show(&c)), ("data", show(self.data)), ("strategy", strategy.into()), ("start", secs(start)), ("end", secs(end)), ("out", show(&out))])?;
        match at_engines::spec::read_json(&out)? { Value::Array(v) if v.is_empty() => Err(format!("{strategy}: the replay spec is empty")), Value::Array(v) => Ok(v), one => Ok(vec![one]) }
    }
    fn replay(&self, spec: &Value, data: &Path, start: i64, end: i64, out: &Path, more: &[(&str, String)]) -> Res<()> {
        let f = self.tmp.join("run.spec.json");
        std::fs::write(&f, spec.to_string()).map_err(|e| e.to_string())?;
        let mut args = vec![("spec", show(&f)), ("data", show(data)), ("start", secs(start)), ("end", secs(end)), ("out", show(out))];
        args.extend(more.iter().cloned());
        self.call("replay", &args)
    }

    /// 한 전략을 WARMUP 부터 end 까지 → 그 전략 엔진들의 거래(열린 것 포함). 시세 저장소 = 봇이 읽는 것(market_snapshot 은 어제까지의 사본이라 오늘 봉이 없다).
    pub fn trades(&self, cfg: &Value, strategy: &str, end: i64) -> Res<Vec<Trade>> {
        let io = |e: std::io::Error| e.to_string();
        let (start, out, seen) = (parse_iso(WARMUP)?, self.tmp.join("out.jsonl"), self.tmp.join("in"));
        let mut spec = self.specs(cfg, strategy, start, end)?;
        for s in &mut spec { s["since"] = "1970-01-01".into() }      // 새 장부의 거래를 모두 센다(운영 값 = 지갑을 나눈 날부터)
        let live = self.data.join("market");
        let data = if live.is_dir() {
            std::fs::create_dir_all(seen.join("market_snapshot")).map_err(io)?;
            let link = |from: PathBuf, to: PathBuf| std::os::unix::fs::symlink(std::fs::canonicalize(from)?, to);
            link(live, seen.join("market_snapshot/market")).map_err(io)?;
            for x in std::fs::read_dir(self.data).map_err(io)? {
                let x = x.map_err(io)?;
                if x.file_name() != "market_snapshot" && x.path().exists() { link(x.path(), seen.join(x.file_name())).map_err(io)? }
            }
            seen.as_path()
        } else { self.data };
        let wd = self.tmp.join("wd");
        std::fs::create_dir_all(&wd).map_err(io)?;
        self.replay(&Value::Array(spec), data, start, end, &out, &[("state", show(&wd))])?;
        let text = std::fs::read_to_string(&out).map_err(io)?;
        let mut rows = text.lines().map(|l| serde_json::from_str::<Value>(l).map_err(|e| format!("replay result: {e}"))).collect::<Res<Vec<_>>>()?;
        let last = rows.pop().filter(|x| x["open_rows"].is_array()).ok_or("the replay result is empty")?;
        // funding that does not cover the holding = a silent 0 → not compared
        let gaps: Vec<String> = last["funding_gaps"].as_object().into_iter().flatten().map(|(k, v)| { let t = |i: usize| v[i].as_i64().map_or("unknown".into(), |x| iso_naive(x * 1000)[..16].replace('T', " ")); format!("{k} data ends {} · asked for {}", t(0), t(1)) }).collect();
        if !gaps.is_empty() { return Err(format!("the funding data does not cover the holding (after it funding counted as 0): {}", gaps.join(", "))) }
        rows.iter().map(|r| (r, true)).chain(last["open_rows"].as_array().unwrap().iter().map(|r| (r, false))).map(|(r, closed)| {
            let bad = |k: &str| format!("a replayed trade has no {k}: {r}");
            let (s, n) = (|k: &str| r[k].as_str().ok_or_else(|| bad(k)), |k: &str| r[k].as_f64().ok_or_else(|| bad(k)));
            Ok(Trade { engine: s("engine")?.into(), symbol: s("symbol")?.into(), opened: at(s("opened_at")?)?, closed: if closed { Some(at(s("closed_at")?)?) } else { None }, size: n("size_usd")?, pnl: if closed { Some(n("pnl_usd")?) } else { None } })
        }).collect()
    }
    /// 주식 엔진을 봇과 같은 첫날·처음 금액·현금 이자로 다시 → 지갑. 봇처럼 배당을 현금으로 받는다.
    pub fn wallet(&self, cfg: &Value, e: &Eng, bot: &Value) -> Res<Value> {
        let (mut cfg, curve) = (cfg.clone(), bot["equity_curve"].as_array().ok_or("the wallet has no equity_curve")?);
        let day = |x: Option<&Value>| x.and_then(|x| x[0].as_str()).ok_or("the wallet has no date".to_string()).and_then(|d| parse_iso(&format!("{d}T00:00:00")));
        let (a, z) = (day(curve.first())?, day(curve.last())?);
        let sec = &mut cfg["equity"][&e.strategy];
        if !sec.is_object() { return Err(format!("the config has no equity.{}", e.strategy)) }
        for (k, v) in [("name", e.name.clone().into()), ("backfill", false.into()), ("enabled", true.into())] { sec[k] = v }
        let dir = self.data.join(sec["data_dir"].as_str().unwrap_or("data/ohlcv").trim_start_matches("data/"));
        let mut spec = self.specs(&cfg, &e.strategy, a, z)?.swap_remove(0);
        let base = std::fs::canonicalize(dir.parent().unwrap()).map_err(|x| format!("{}: {x}", dir.display()))?;
        let own = |k: &str| bot[k].as_f64().ok_or_else(|| format!("the wallet of {} has no {k}", e.name));      // run again with a guessed value it would be another wallet
        for (k, v) in [("initial_capital", own("initial_capital")?.into()), ("floor_apr", own("floor_apr")?.into()), ("data_dir", format!("data/{}", dir.file_name().unwrap().to_string_lossy()).into()), ("pay_dividends", true.into())] { spec[k] = v }
        let out = self.tmp.join("wallet.json");
        self.replay(&spec, &base, a, z, &out, &[])?;
        at_engines::spec::read_json(&out)
    }
}
fn show(p: &Path) -> String { p.to_string_lossy().into_owned() }
fn secs(us: i64) -> String { format!("{}", us as f64 / 1e6) }

/// 명령 `at-jobs parity [전략]` — 전략을 적으면 봉과 상관없이 그것도. AT_BOT = at-bot 실행 파일(기본 = PATH 의 at-bot), AT_DATA_ROOT = 자료 폴더.
pub fn main(force: Option<&str>, now: f64) -> Res<()> {
    let (root, data, now) = (PathBuf::from("."), PathBuf::from(std::env::var("AT_DATA_ROOT").unwrap_or_else(|_| "data".into())), (now * 1e6) as i64);
    let dir = root.join("results/parity");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let lock = std::fs::File::create(dir.join(".lock")).map_err(|e| format!("{}: {e}", dir.display()))?;
    match lock.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) => { println!("another parity run is going on — skipped"); return Ok(()) }
        Err(e) => return Err(format!("lock: {e}")),
        Ok(()) => {}
    }
    let (cfg, bin, db) = (at_runtime::yaml::config(&root.join("config.yaml"))?, std::env::var("AT_BOT").unwrap_or_else(|_| "at-bot".into()), data.join("trades.db"));
    let tmp = std::env::temp_dir().join(format!("parity_{}", std::process::id()));
    let fresh = || -> Res<()> { 
        std::fs::remove_dir_all(&tmp).ok();      // 앞 재생의 것(처음엔 없다)
        std::fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display())) };
    let bot = Bot { bin: &bin, data: &data, tmp: &tmp };
    let src = Src { data: &data, now: now / 1000, get: &crate::web::get, pause: Duration::from_millis(250) };
    let w = Watch {
        root: &root, data: &data, cfg: &cfg, now,
        fetch: &|s| src.ready(&cfg, s, fetch_from(s) / 1000),
        replay: &|s| { fresh()?; bot.trades(&cfg, s, now) },
        equity: &|e, b| { fresh()?; bot.wallet(&cfg, e, b) },
        send: &|m| alerts::put(&alerts::outbox(), now as f64 / 1e6, "parity_watch", "warning", m),
    };
    let r = roster(&db).and_then(|es| w.run(&es, &db, force));
    std::fs::remove_dir_all(&tmp).ok();      // 임시 폴더 — 남아도 결과와 무관
    let r = r?;
    if !r.is_empty() { println!("{} compared: {}", r.len(), r.iter().map(|x| format!("{} {}", x.0, x.1)).collect::<Vec<_>>().join(", ")) }
    Ok(())
}
