//! The parity watch — whenever an engine's bar has closed, compares the paper ledger with the replay of the same engine (at-bot replay). Brought over from the old Python parity watch.
//! Results = results/parity/<engine>.json · history.jsonl · state.json (in the shape the screens read); new mismatches, cleared ones and failures go to the alert outbox.
//! Always compares everything from SINCE on → after a delay or a death the next run catches up by itself.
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
/// The replay warms up from here — too short a warm-up gives another path of capital and so other sizes. shortcut: a fixed date makes the replay longer every day, measure it again in a year.
const WARMUP: &str = "2026-01-01T00:00:00";
/// Time for the bot to finish deciding and exiting after a bar closes.
const SETTLE: i64 = 600;
const BAD: [&str; 3] = ["exit_differs", "paper_only", "replay_only"];
const WAIT_ALERT_AT: i64 = 3;
/// A gap in the bot's log longer than this = the bot had stopped (it logs every minute or every 5).
const DOWN_GAP: i64 = 900;

/// Times = UTC µs. No `closed` = an open position.
#[derive(Clone, Debug, PartialEq)]
pub struct Trade { pub engine: String, pub symbol: String, pub opened: i64, pub closed: Option<i64>, pub size: f64, pub pnl: Option<f64>, pub how: Option<How> }
/// How a trade came to its profit: profit = side × quantity × (exit − entry) + funding − fees. fees None = the record does not say.
#[derive(Clone, Debug, PartialEq)]
pub struct How { pub side: f64, pub qty: f64, pub entry: f64, pub exit: f64, pub funding: f64, pub fees: Option<f64> }
/// Read from a trade's metadata. None = it has no single side with an entry and an exit price (a strategy that trades two markets at once), or it cannot be read.
pub fn how(meta: &Value, size: f64) -> Option<How> {
    let (m, s) = (at_runtime::meta::meta(meta), |v: &Value| v.as_f64().filter(|x| x.is_finite()));
    let side = match m["direction"].as_str().or(m["side"].as_str())? { "long" => 1.0, "short" => -1.0, _ => return None };
    let price = |k: &str| s(&m[k]).filter(|x| *x > 0.0);
    let (entry, exit) = (price("entry_price")?, price("exit_price")?);
    let first = s(&m["entry_fee_usd"]).or(s(&m["entry_state"]["entry_fee_usd"])).or(s(&m["entry_state"]["entry_fee"]));
    let qty = [&m["quantity"], &m["entry_state"]["quantity"], &m["entry_state"]["filled_qty"]].into_iter().find_map(|v| s(v).filter(|x| *x > 0.0)).unwrap_or(size / entry);      // the size of records before 2026-12-04 is the amount before rounding to lots
    if qty.is_nan() || qty <= 0.0 { return None }
    let funding = if m["funding_usd"].is_null() { 0.0 } else { s(&m["funding_usd"])? };      // not written = none was booked
    Some(How { side, qty, entry, exit, funding, fees: first.map(|f| f + s(&m["exit_fee_usd"]).unwrap_or(f * exit / entry)) })      // no exit fee written = the same rate on the exit amount
}
#[derive(Clone, Debug, PartialEq)]
pub struct Item { pub kind: &'static str, pub engine: String, pub symbol: String, pub bar: String, pub paper: Option<Trade>, pub replay: Option<Trade>, pub note: String }
#[derive(Clone, Debug, PartialEq)]
pub struct Eng { pub name: String, pub strategy: String, pub bar: i64, pub aux: Option<Aux> }
/// A stock engine — its wallet file is compared, not the ledger.
#[derive(Clone, Debug, PartialEq)]
pub struct Aux { pub state: String, pub status: String, pub calendar: String }

/// From where to fetch data (µs). A listing-event engine: only the listings inside the comparison window (the replay trades every listing it has data for → older listings would change the capital by their profit, and with it the sizes). The fetching side looks ten days further back by itself.
pub fn fetch_from(strategy: &str) -> i64 { parse_iso(if feed(strategy).is_some_and(Feed::listings) { SINCE } else { WARMUP }).unwrap() }
/// An engine whose judgement settings changed is compared from that deploy (the registration's `since`) — earlier trades used the old settings.
pub fn since(engine: &str) -> i64 { registry::strategies().iter().flat_map(|s| s.since).filter(|c| engine.starts_with(c.0)).map(|c| c.1).chain([SINCE]).map(|t| parse_iso(t).unwrap()).max().unwrap() }
fn feed(strategy: &str) -> Option<Feed> { registry::find(strategy).and_then(|s| s.feed) }
/// Enters many times a day → compared by date.
fn continuous(strategy: &str) -> bool { registry::find(strategy).is_some_and(|s| s.continuous) }

fn seconds(iv: &str) -> i64 {
    let iv = iv.trim().to_lowercase();
    let unit = match iv.chars().last() { Some('m') => 60, Some('h') => 3600, Some('d') => DAY, Some('w') => 7 * DAY, _ => return 0 };
    iv[..iv.len() - 1].parse::<i64>().unwrap_or(0) * unit      // 0 = unknown → run reports it as a failure
}

// ── comparing ──
/// Same bar but another trade? Bot and replay have different capital, so sizes differ a little (12-27, 24 measured: 0.77–1.24 times, returns up to 2.3 points apart) → only beyond twice the size or 3 points does it count as different. A flipped direction shows in the return.
fn unlike(p: &Trade, r: &Trade) -> Option<String> {
    let k = p.size / r.size;
    if p.size > 0.0 && r.size > 0.0 && !(0.5..=2.0).contains(&k) { return Some(format!("size {k:.2}x")) }
    let of = |t: &Trade| t.pnl.filter(|_| t.size > 0.0).map(|x| x / t.size * 100.0);
    of(p).zip(of(r)).filter(|(a, b)| (a - b).abs() > 3.0).map(|(a, b)| format!("return {a:+.1}% against {b:+.1}%"))
}
/// A pair = same symbol, entry bars at most 1 apart (daily: the same day only), nearest first, one to one. Exit bars more than 1 apart, only one side open, or size or return far apart (in note) = exit_differs.
/// blocks = times a risk limit stopped an entry of that engine — within 1 bar of the entry it explains why the bot did not buy.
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

/// Why paper made another profit than the replay, in dollars (closed trades only). The parts add up to the difference; what they do not explain stands in `rest`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gap { pub paper: f64, pub replay: f64, pub parts: BTreeMap<&'static str, f64>, pub pairs: i64, pub whole: i64 }
pub const PARTS: [&str; 10] = ["size", "entry", "exit", "exit_time", "fees", "funding", "paper_only", "replay_only", "stopped", "rest"];
pub fn gap(items: &[Item]) -> Gap {
    let mut g = Gap { parts: PARTS.iter().map(|k| (*k, 0.0)).collect(), ..Default::default() };
    for i in items {
        let pnl = |t: &Option<Trade>| t.as_ref().and_then(|t| t.pnl);
        let (p, r) = (pnl(&i.paper), pnl(&i.replay));
        if p.is_none() && r.is_none() { continue }      // both still open
        let (a, b) = (p.unwrap_or(0.0), r.unwrap_or(0.0));
        (g.paper += a, g.replay += b);
        let mut add = |k: &'static str, v: f64| *g.parts.get_mut(k).unwrap() += v;
        let late = match i.kind { "risk_blocked" | "bot_down" => "stopped", "exit_differs" if i.note.is_empty() => "exit_time", _ => "exit" };
        let (Some(x), Some(y)) = (&i.paper, &i.replay) else { add(match i.kind { "risk_blocked" | "bot_down" => "stopped", "paper_only" => "paper_only", _ => "replay_only" }, a - b); continue };
        if p.is_none() || r.is_none() { add(late, a - b); continue }      // one side is still holding
        g.pairs += 1;
        let (Some(h), Some(k)) = (&x.how, &y.how) else { g.whole += 1; add("rest", a - b); continue };
        if h.side != k.side { g.whole += 1; add("rest", a - b); continue }
        let (q, n) = (h.qty, h.qty / k.qty);      // how many times the replay's quantity
        let l = [("size", b * (n - 1.0)), ("entry", h.side * q * (k.entry - h.entry)), (late, h.side * q * (h.exit - k.exit)), ("funding", h.funding - n * k.funding), ("fees", h.fees.zip(k.fees).map_or(0.0, |(u, v)| n * v - u))];
        for (k, v) in l { add(k, v) }
        add("rest", a - b - l.iter().map(|x| x.1).sum::<f64>());
    }
    g
}

/// Stretches without a line in the bot's log (bot.log.1 + bot.log) = the bot had stopped. Silence after the last line is not judged. No file = skipped, unreadable = an error.
pub fn down(logs: &Path) -> Res<Vec<(i64, i64)>> {
    let mut t = vec![];
    for f in ["bot.log.1", "bot.log"] {
        let b = match std::fs::read(logs.join(f)) { Ok(b) => b, Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue, Err(e) => return Err(format!("{f}: {e}")) };
        t.extend(b.split(|c| *c == b'\n').filter_map(|l| std::str::from_utf8(l.get(..19)?).ok()).filter(|l| l.as_bytes()[10] == b' ').filter_map(|l| parse_iso(l).ok()));
    }
    t.sort_unstable();
    Ok(t.windows(2).filter(|w| w[1] - w[0] > DOWN_GAP * S).map(|w| (w[0], w[1])).collect())
}
/// If the bot had stopped at the replay's entry (or at the exit, when exits differ), it is not the strategy's mismatch.
pub fn mark_down(items: &mut [Item], gaps: &[(i64, i64)]) {
    for x in items {
        let at = match (x.kind, &x.replay) { ("replay_only", Some(r)) => Some(r.opened), ("exit_differs", Some(r)) if x.note.is_empty() => r.closed, _ => None };
        let Some((a, b)) = at.and_then(|t| gaps.iter().find(|g| (g.0..=g.1).contains(&t))) else { continue };
        let show = |t: i64| iso_naive(t)[5..16].replace('T', " ");
        (x.kind, x.note) = ("bot_down", format!("bot down {}~{} UTC", show(*a), show(*b)));
    }
}

/// Stock engines: the bot's wallet against one run again from the first day on the same daily bars — holdings and trades (date, symbol, side) only. Shares and amounts drift a little through dividend adjustment.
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

// ── alerts ──
/// Result of one run → (texts to send, new state). The first run takes the mismatches already there as its baseline and sends one line. A new mismatch and its clearing are told once each (only for engines compared this time), late data at the third time in a row, the same failure once until it recovers.
pub fn alerts(state: &J, ok: &BTreeMap<String, Vec<Item>>, waits: &[(String, bool)], errors: &BTreeMap<String, String>, well: &BTreeSet<String>) -> (Vec<String>, J) {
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
    let mut now_err: BTreeSet<String> = errors.iter().map(|(k, v)| format!("{k}|{v}")).collect();
    msgs.extend(now_err.difference(&err_seen).map(|k| format!("⚠️ Strategy parity failed {}", k.replacen('|', ": ", 1))));
    // well = the strategies (not engines) compared this time without a failure. One that was not due, or still waits for data, has not recovered
    now_err.extend(err_seen.into_iter().filter(|k| { let s = k.split('|').next().unwrap_or(""); !well.contains(s) && !errors.contains_key(s) }));
    (msgs, state.clone().with("seen", list(&seen)).with("wait_streak", streak).with("baselined", true).with("error_seen", list(&now_err)))
}

// ── ledger ──
fn open(db: &Path) -> Res<Connection> {
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| format!("{}: {e}", db.display()))?;
    c.busy_timeout(Duration::from_secs(10)).map_err(|e| e.to_string())?;
    Ok(c)
}
/// No such table = None — other errors, such as a lock, are passed up (swallowed as an empty list the comparison would silently be skipped).
fn rows<T>(c: &Connection, table: &str, cols: &str, f: impl FnMut(&Row) -> rusqlite::Result<T>) -> Res<Option<Vec<T>>> {
    let e = |x: rusqlite::Error| format!("{table}: {x}");
    if c.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?", [table], |r| r.get::<_, i64>(0)).map_err(e)? == 0 { return Ok(None) }
    let mut q = c.prepare(&format!("SELECT {cols} FROM {table}")).map_err(e)?;
    let got = q.query_map([], f).map_err(e)?.collect::<rusqlite::Result<Vec<T>>>().map_err(e)?;
    Ok(Some(got))
}
/// The engines to compare: coin engines that are on (engine_control) + stock engines (deploy_roster).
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
/// Trades and open positions of the ledger (entered after SINCE), and entries stopped by a risk limit (engine, time).
pub fn paper(db: &Path) -> Res<(Vec<Trade>, Vec<(String, i64)>)> {
    let c = open(db)?;
    type Raw = (String, String, f64, Option<f64>, String, Option<String>, Option<String>);
    let raw = |r: &Row| -> rusqlite::Result<Raw> { Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)) };
    let mut all: Vec<Raw> = rows(&c, "trades", "engine, symbol, size_usd, pnl_usd, opened_at, closed_at, metadata", raw)?.ok_or("no table trades")?;
    all.extend(rows(&c, "open_positions", "engine, symbol, size_usd, NULL, opened_at, NULL, NULL", raw)?.ok_or("no table open_positions")?);
    let from = parse_iso(SINCE)?;
    let mut out = vec![];
    for (engine, symbol, size, pnl, o, z, m) in all {
        let t = Trade { engine, symbol, size, pnl, opened: at(&o)?, closed: z.map(|z| at(&z)).transpose()?, how: m.and_then(|m| how(&m.into(), size)) };
        if t.opened >= from { out.push(t) }
    }
    let b = rows(&c, "risk_blocks", "engine, blocked_at", |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.unwrap_or_default();
    Ok((out, b.into_iter().map(|(e, t)| Ok((e, at(&t)?))).collect::<Res<Vec<_>>>()?.into_iter().filter(|x| x.1 >= from).collect()))
}
/// Time text of the ledger (separated by T or a space, UTC when no zone is given).
fn at(s: &str) -> Res<i64> { parse_iso(s.strip_suffix('Z').unwrap_or(s)) }

// ── bars and data ──
/// Number of the bar that has ended by now. Coins = moves on at close + SETTLE, stocks = time of the latest regular session that ended (30 minutes past the close). Unknown bar length = None.
pub fn bar_no(e: &Eng, now: i64) -> Option<i64> {
    let s = now.div_euclid(S);
    match &e.aux {
        _ if e.bar <= 0 => None,
        Some(a) if a.status == "ok" && a.calendar == "US" => cal::session(cal::last_done(now / 1000)).map(|x| (x.1 + 30 * 60_000) / 1000),
        _ => Some((s - SETTLE).div_euclid(e.bar)),
    }
}
/// The bar files the replay reads (from the data folder) and their bar length (s). Listing-event bars are 1-minute and are checked when the spec is made.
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
/// Files without the bar that has just ended — the replay runs on stale data too, and it would look like 'only the bot traded'. A last bar saved before it closed is stale as well. Files that ended before the comparison starts (delisted) and missing files (the replay stops on those) are left out.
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

// ── one run ──
/// The three things done outside: fetching data (what did not come) · replaying a strategy (trades) · replaying a stock engine (wallet). Fakes in tests.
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
        // A stock engine being wound down (drain_only): the bot has sold everything while the replay goes on holding — comparing them gives a false mismatch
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
        if !p.exists() { return Ok(vec![]) }      // its first day is not over yet
        let bot = at_engines::spec::read_json(&p)?;
        if bot["equity_curve"].as_array().ok_or_else(|| format!("{}: no equity_curve", a.state))?.is_empty() { return Ok(vec![]) }      // the first day is not over yet
        Ok(compare_equity(&e.name, &bot, &(self.equity)(e, &bot)?))
    }

    /// Compares the engines whose bar has closed and returns (engine, state). force = that strategy whatever its bar.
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
        state.set("last_run", iso_utc(self.now));      // a sign of life — written first because the replay takes long
        write(&path, &state)?;
        if due.is_empty() { return if lost.is_empty() { Ok(vec![]) } else { Err(lost.into_iter().map(|x| x.1).collect::<Vec<_>>().join(" · ")) } }
        let ((paper, blocks), gaps) = (paper(db)?, down(&self.root.join("logs"))?);
        let mut bars = last;
        let (mut ok, mut waits, mut errors, mut done, mut history) = (BTreeMap::new(), vec![], BTreeMap::from_iter(lost), vec![], String::new());
        let mut well = BTreeSet::new();
        for (s, es) in due {
            well.insert(s.to_string());
            for (e, (name, got)) in es.iter().zip(self.strategy(s, &es, &paper, &blocks, &gaps)) {
                let (status, error, items, rep) = match got {
                    Got::Ok(i, r) => ("ok", None, i, r), Got::Unsupported => ("unsupported", None, vec![], vec![]),
                    Got::Wait(w) => ("data_wait", Some(w), vec![], vec![]), Got::Error(w) => ("error", Some(w), vec![], vec![]),
                };
                let mut counts = obj! {};
                for i in &items { counts.set(i.kind, counts.get(i.kind).and_then(J::i).unwrap_or(0) + 1) }
                let when = |t: i64| iso_utc(t).replace('T', " ");
                let trade = |t: &Trade| obj! { "engine" => t.engine.clone(), "symbol" => t.symbol.clone(), "opened_at" => when(t.opened), "closed_at" => t.closed.map(when), "size_usd" => t.size, "pnl_usd" => t.pnl };
                let g = gap(&items);
                let why = (status == "ok" && e.aux.is_none()).then(|| obj! { "since" => &iso_utc(since(&name))[..10], "paper" => g.paper, "replay" => g.replay, "pairs" => g.pairs, "whole" => g.whole, "parts" => g.parts.iter().fold(obj! {}, |o, (k, v)| o.with(k, *v)) });      // a stock wallet is compared by its trades, not by profit
                let r = obj! {
                    "strategy" => s, "checked_at" => iso_utc(self.now),
                    "items" => items.iter().map(|i| obj! { "kind" => i.kind, "engine" => i.engine.clone(), "symbol" => i.symbol.clone(), "entry_bar" => i.bar.clone(), "paper" => i.paper.as_ref().map(trade), "replay" => i.replay.as_ref().map(trade), "note" => i.note.clone() }).collect::<Vec<_>>(),
                    "replay_trades" => rep.iter().map(|t| obj! { "symbol" => t.symbol.clone(), "opened_at" => when(t.opened), "closed_at" => t.closed.map(when), "pnl_usd" => t.pnl }).collect::<Vec<_>>(),
                    "error" => error.clone(), "gap" => why, "engine" => name.clone(), "status" => status, "counts" => counts.clone(), "bar_seconds" => e.bar, "calendar" => e.aux.is_some(),
                };
                write(&self.out().join(format!("{name}.json")), &r)?;
                history += &(obj! { "engine" => name.clone(), "checked_at" => iso_utc(self.now), "status" => status, "counts" => counts }.dumps() + "\n");
                if let Some(b) = bar_no(e, self.now).filter(|_| status != "data_wait") { bars.set(&name, b) }      // waiting = again next time
                waits.push((name.clone(), status == "data_wait"));
                if let ("error", Some(w)) = (status, error) { errors.insert(s.to_string(), w); }
                if matches!(status, "error" | "data_wait") { well.remove(s); }
                if status == "ok" { ok.insert(name.clone(), items); }
                done.push((name, status));
            }
        }
        let h = self.out().join("history.jsonl");
        std::fs::OpenOptions::new().create(true).append(true).open(&h).and_then(|mut f| f.write_all(history.as_bytes())).map_err(|e| format!("{}: {e}", h.display()))?;
        let (msgs, state) = alerts(&state, &ok, &waits, &errors, &well);
        let sent: Vec<String> = msgs.iter().filter_map(|m| (self.send)(m).err()).collect();      // 'told' is written after the outbox — a death in between tells it once more (better than losing it)
        write(&path, &state.with("last_bar", bars))?;
        if sent.is_empty() { Ok(done) } else { Err(format!("could not leave the alert: {}", sent.join(" · "))) }
    }
}
fn write(p: &Path, x: &J) -> Res<()> {
    let (e, tmp) = (|e: std::io::Error| format!("{}: {e}", p.display()), PathBuf::from(format!("{}.tmp", p.display())));
    std::fs::create_dir_all(p.parent().unwrap()).map_err(e)?;
    std::fs::write(&tmp, x.indented()).and_then(|_| std::fs::rename(&tmp, p)).map_err(e)
}

// ── replay (at-bot) ──
/// Calls the replay: the program, the data folder, and the quote store in that folder.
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

    /// One strategy from WARMUP to end → the trades of its engines (open ones too). Quote store = the one the bot reads (market_snapshot is a copy up to yesterday, without today's bars).
    pub fn trades(&self, cfg: &Value, strategy: &str, end: i64) -> Res<Vec<Trade>> {
        let io = |e: std::io::Error| e.to_string();
        let (start, out, seen) = (parse_iso(WARMUP)?, self.tmp.join("out.jsonl"), self.tmp.join("in"));
        let mut spec = self.specs(cfg, strategy, start, end)?;
        for s in &mut spec { s["since"] = "1970-01-01".into() }      // count every trade of the new book (in operation it is from the day the wallets were split)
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
            Ok(Trade { engine: s("engine")?.into(), symbol: s("symbol")?.into(), opened: at(s("opened_at")?)?, closed: if closed { Some(at(s("closed_at")?)?) } else { None }, size: n("size_usd")?, pnl: if closed { Some(n("pnl_usd")?) } else { None }, how: how(&r["metadata"], n("size_usd")?) })
        }).collect()
    }
    /// Runs a stock engine again from the bot's first day, amount and cash interest → its wallet. Dividends are taken as cash, like the bot does.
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

/// The command `at-jobs parity [strategy]` — a named strategy is compared whatever its bar. AT_BOT = the at-bot program (default = at-bot on the PATH), AT_DATA_ROOT = data folder.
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
        std::fs::remove_dir_all(&tmp).ok();      // from the replay before (none the first time)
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
    std::fs::remove_dir_all(&tmp).ok();      // a temp folder — if it stays, the result is not affected
    let r = r?;
    if !r.is_empty() { println!("{} compared: {}", r.len(), r.iter().map(|x| format!("{} {}", x.0, x.1)).collect::<Vec<_>>().join(", ")) }
    Ok(())
}
