//! Bar-close emulator (at-ops clock): runs the operating wiring (quotes, desk, trading, second program) in temp containers whose clock is moved to just before the next bar close, and measures the decisions at the close.
//! Operating volumes are only read, ledger and wallets are copies of a backup taken just now, and no alert keys are given. The exchanges are really asked; only bars that do not exist yet are filled with the values of a day before (stocks: the last trading day) — `curl` of this file stands in for curl inside the containers.
//! What differs from the real thing: how long an exchange takes to publish a bar just closed is imitated only by daily_late and daily_missing · the bar values are made up, so trading results mean nothing (only times, gaps, errors and whether an exit happens once).
//! Stocks (case `stocks`): one rehearsal per market that has a registered symbol or an engine, read from config/instruments.yaml, the specs and the list in at-data — a new country needs no edit here. The daily file and the store bar of every registered symbol are judged, then the engines, if there are any. The clock goes to that market's next final daily bar. Not seen: how late the source really brings a closed day, and splits or dividends of a day that has not happened.
use crate::{ls, now_s, run, stack, stopped, Res};
use at_data::{calendar::{iso, Calendar}, collect::{files_day, registered_stocks}, day::needs, source::yahoo::COLUMNS, store::{Series, Store}, venue::Place};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

const DAY_MS: i64 = 86_400_000;

// ── inside the container: what stands in for curl ──

/// What is really asked for one address: (address, ms to add to the times of the answer). step = its length for bars, 0 for funding, None for neither (only the time fields are moved forward).
#[derive(Debug, PartialEq)]
pub struct Ask { pub urls: Vec<(String, i64)>, pub step: Option<i64> }

fn param(url: &str, k: &str) -> Option<i64> { url.split(['?', '&']).find_map(|p| p.strip_prefix(k)?.strip_prefix('=')?.parse().ok()) }
fn step_of(tf: &str) -> Option<i64> {
    let i = tf.find(|c: char| !c.is_ascii_digit())?;
    Some(tf[..i].parse::<i64>().ok()? * match &tf[i..] { "m" => 60_000, "h" | "H" | "Hutc" => 3_600_000, "d" | "Dutc" => DAY_MS, _ => return None })
}
/// A span that already exists is asked as it is; one that has passed only on the moved clock is asked a day back (moved by more than a day: as many days back as it takes to reach bars that exist).
pub fn ask(url: &str, now: i64, ahead: i64) -> Ask {
    let (path, real) = (url.split('?').next().unwrap_or(""), now - ahead);
    let word = |k: &str| url.split(['?', '&']).find_map(|p| p.strip_prefix(k)?.strip_prefix('='));
    let span = || -> Option<(i64, i64, i64, [&str; 2])> {
        if path.ends_with("/klines") { let (s, f) = (step_of(word("interval")?)?, param(url, "startTime")?); return Some((s, f, f + param(url, "limit")? * s, ["startTime", ""])) }
        if path.ends_with("/market/candles") || path.ends_with("/market/history-candles") { return Some((step_of(word("bar")?)?, param(url, "before")? + 1, param(url, "after")?, ["before", "after"])) }
        if path.ends_with("/fundingRate") { return Some((0, param(url, "startTime")?, param(url, "endTime")? + 1, ["startTime", "endTime"])) }
        None
    };
    let Some((step, from, to, keys)) = span().filter(|_| ahead > 0) else { return Ask { urls: vec![(url.into(), 0)], step: None } };
    let (last, back) = ((to - 1).min(now), DAY_MS * ((ahead + DAY_MS - 1) / DAY_MS));
    let (head, query) = url.split_once('?').unwrap_or((url, ""));
    let old = || format!("{head}?{}", query.split('&').map(|p| match p.split_once('=') { Some((k, v)) if keys.contains(&k) => format!("{k}={}", v.parse::<i64>().map_or(v.into(), |t| (t - back).to_string())), _ => p.into() }).collect::<Vec<_>>().join("&"));
    let mut urls = vec![];
    if from + step <= real || last < from { urls.push((url.into(), 0)) }
    if last >= from && last + step > real { urls.push((old(), back)) }
    Ask { urls, step: Some(step) }
}

fn int(v: &Value) -> Option<i64> { v.as_i64().or_else(|| v.as_str()?.parse().ok()) }
/// Later by d in the same form (text stays text).
fn later(v: &mut Value, d: i64) { if let Some(t) = int(v) { *v = if v.is_string() { json!((t + d).to_string()) } else { json!(t + d) } } }
/// The exchange's own 'now' — if it does not fit the moved clock it reads as a stale value.
fn clocked(v: &mut Value, ahead: i64) {
    let one = |x: &mut Value| if let Some(o) = x.as_object_mut() { for k in ["serverTime", "ts", "time", "trade_timestamp", "timestamp"] { if let Some(t) = o.get_mut(k) { later(t, ahead) } } };
    one(v);
    for l in [v.as_array().is_some(), v["data"].as_array().is_some()].into_iter().enumerate().filter(|x| x.1).map(|x| x.0) { for x in (if l == 0 { v.as_array_mut() } else { v["data"].as_array_mut() }).into_iter().flatten() { one(x) } }
}
/// Is this the address at-data makes for a stock symbol's daily bars?
fn is_daily(url: &str) -> bool {
    let sym = url.split('?').next().and_then(|p| p.rsplit('/').next());
    sym.zip(param(url, "period2")).is_some_and(|(s, t)| Place::ALL.iter().filter_map(|p| p.stocks()).any(|m| m.source().url(s, t * 1000).is_ok_and(|u| u == url)))
}
/// Is this a question to the second source of a stock market? It never leaves the emulator: nobody has the close of a day that has not happened. The empty answer is what the source gives for a day it does not have, so at-data notes "not compared" and goes on.
pub fn is_check(url: &str) -> bool {
    Place::ALL.iter().filter_map(|p| p.stocks()?.second_source()).any(|x| x.by.url("*", 0).split('*').next().is_some_and(|head| url.starts_with(head)))
}
/// The stock source's answer once the clock is ahead: every session that is final by the moved clock but not in reality becomes a copy of the last whole day before it, in place of the half-done bar the source gives during a session. The last session that is really final becomes that copy too while the source leaves it empty (Yahoo does for some hours of the night).
/// None = nothing to add, or not a whole answer of a stock market we know — then it stays as it came and at-data judges it.
fn finish(v: &mut Value, now: i64, real: i64) -> Option<()> {
    if !v["chart"]["error"].is_null() { return None }
    let r = v.pointer_mut("/chart/result/0")?;
    let c = Place::ALL.iter().filter_map(|p| p.stocks()).find(|s| r["meta"]["exchangeTimezoneName"] == s.zone())?.calendar();
    let done = c.last_done(real);
    let new: Vec<Value> = (done + 1..=c.last_done(now)).filter_map(|d| c.session(d)).map(|(open, _)| json!(open / 1000)).collect();
    if new.is_empty() { return None }
    let mut time = r["timestamp"].as_array()?.clone();
    let mut cols = COLUMNS.iter().map(|p| r.pointer(p)?.as_array().filter(|a| a.len() == time.len()).cloned()).collect::<Option<Vec<_>>>()?;
    let days = time.iter().map(|t| Some(c.day_of(t.as_i64()? * 1000))).collect::<Option<Vec<_>>>()?;
    let keep = days.iter().position(|d| *d > done).unwrap_or(days.len());
    let like = (0..keep).rev().find(|i| cols.iter().all(|x| !x[*i].is_null()))?;
    for (x, p) in cols.iter_mut().zip(COLUMNS) {
        let last = x[like].clone();
        x.truncate(keep);
        if days[keep - 1] == done { x[keep - 1] = last.clone() }
        x.resize(keep + new.len(), last);
        *r.pointer_mut(p)? = json!(x);
    }
    time.truncate(keep);
    time.extend(new);
    r["timestamp"] = json!(time);
    Some(())
}
/// Answers received → the answer the exchange would give on the moved clock. If one of them is an error it is passed on as it is (not dressed up as bars).
pub fn answer(a: &Ask, mut bodies: Vec<Value>, now: i64, ahead: i64, hold: i64) -> Value {
    let Some(step) = a.step else { let mut v = bodies.swap_remove(0); if is_daily(&a.urls[0].0) { finish(&mut v, now, now - ahead); } else { clocked(&mut v, ahead) } return v };
    let okx = bodies[0].is_object();
    if let Some(i) = bodies.iter().position(|b| !(if b.is_object() { &b["data"] } else { b }).is_array()) { return bodies.swap_remove(i) }
    let mut rows = BTreeMap::new();
    for (b, (_, add)) in bodies.iter().zip(&a.urls) {
        for r in (if okx { &b["data"] } else { b }).as_array().into_iter().flatten() {
            let Some(t) = int(if step == 0 { &r["fundingTime"] } else { &r[0] }).map(|t| t + add) else { return b.clone() };
            let real = t + step <= now - ahead;                                       // already closed in the real world too
            if real != (*add == 0) || t > now || (!real && step == DAY_MS && !okx && now < t + step + hold && now >= t + step) { continue }
            let mut r = r.clone();
            if step == 0 { later(&mut r["fundingTime"], *add) } else {
                later(&mut r[0], *add);
                if okx { r[8] = json!(if t + step <= now { "1" } else { "0" }) } else { later(&mut r[6], *add) }
            }
            rows.insert(t, r);
        }
    }
    if !okx { return Value::Array(rows.into_values().collect()) }
    let mut v = bodies.swap_remove(0);
    v["data"] = Value::Array(rows.into_values().rev().collect());                     // OKX sends the newest first
    v
}

fn env_ms(k: &str) -> i64 { std::env::var(k).ok().and_then(|s| s.trim().parse::<f64>().ok()).map_or(0, |s| (s * 1000.0) as i64) }
fn real_curl() -> Command { let mut c = Command::new("/usr/bin/curl"); c.env_remove("LD_PRELOAD"); c }
/// Only two kinds of call are changed: a batch of the quote service (-K with several addresses, answers to files) and a direct one (one address, answer to stdout). The rest is passed on. Returns = exit code.
pub fn curl(args: &[String]) -> Res<i32> {
    let (ahead, hold) = (env_ms("EMU_AHEAD_S"), env_ms("EMU_HOLD_S"));
    let now = || (now_s() * 1000.0) as i64;
    let e = |e: std::io::Error| format!("curl (emulator): {e}");
    let batch = args.windows(2).any(|w| w[0] == "-K" && w[1] == "-") && args.iter().any(|a| a.contains("%{urlnum}"));
    if !batch {
        let one = args.last().filter(|u| u.starts_with("https://") && !args.iter().any(|a| a == "-w" || a == "-K"));
        let Some(url) = one else { return real_curl().args(args).status().map_err(e).map(|s| s.code().unwrap_or(1)) };
        let (at, mut bodies) = (ask(url, now(), ahead), vec![]);
        for (u, _) in &at.urls {
            let o = real_curl().args(&args[..args.len() - 1]).arg(u).stderr(Stdio::inherit()).output().map_err(e)?;
            let v = serde_json::from_slice(&o.stdout);
            let (true, Ok(v)) = (o.status.success(), v) else { std::io::stdout().write_all(&o.stdout).map_err(e)?; return Ok(o.status.code().unwrap_or(1)) };      // a failure or an answer that is not JSON goes on as it came
            bodies.push(v);
        }
        println!("{}", answer(&at, bodies, now(), ahead, hold));
        return Ok(0);
    }
    let mut conf = String::new();
    std::io::stdin().read_to_string(&mut conf).map_err(e)?;
    let vals = |k: &str| -> Vec<String> { conf.lines().filter_map(|l| Some(l.strip_prefix(k)?.strip_prefix(" = \"")?.strip_suffix('"')?.to_string())).collect() };
    let (urls, outs) = (vals("url"), vals("output"));
    if urls.is_empty() || urls.len() != outs.len() { return Err("curl (emulator): the numbers of addresses and files differ".into()) }
    // the service asks the second source one address at a time, in a call of its own
    if urls.iter().any(|u| is_check(u)) {
        if urls.len() > 1 { return Err("curl (emulator): the second source was asked together with other addresses".into()) }
        std::fs::write(&outs[0], "[]").map_err(e)?;
        eprintln!("0\t200\t\t\t");
        return Ok(0);
    }
    let asks: Vec<Ask> = urls.iter().map(|u| ask(u, now(), ahead)).collect();
    // First questions go in front so that their numbers stay the same; the rest of those split in two is added behind
    let mut parts: Vec<(usize, usize, String)> = asks.iter().enumerate().map(|(i, _)| (i, 0, outs[i].clone())).collect();
    parts.extend(asks.iter().enumerate().filter(|(_, a)| a.urls.len() > 1).map(|(i, _)| (i, 1, format!("{}.b", outs[i]))));
    let mut c = real_curl().args(args).stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(e)?;
    let text: String = parts.iter().map(|(i, k, f)| format!("url = \"{}\"\noutput = \"{f}\"\n", asks[*i].urls[*k].0)).collect();
    c.stdin.take().ok_or("curl (emulator): no input")?.write_all(text.as_bytes()).map_err(e)?;
    let mut got: Vec<Vec<(usize, String)>> = vec![vec![]; urls.len()];
    // Records when it was asked and answered (on the moved clock) — this tells whether a bar stored late is the exchange's doing or ours
    let t0 = now();
    let mut told = std::fs::OpenOptions::new().create(true).append(true).open("/app/logs/emu_curl.tsv").map_err(e)?;
    for l in std::io::BufReader::new(c.stderr.take().ok_or("curl (emulator): no output")?).lines() {
        let l = l.map_err(e)?;
        let Some((n, rest)) = l.split_once('\t').and_then(|(n, r)| Some((parts.get(n.parse::<usize>().ok()?)?, r))) else { eprintln!("{l}"); continue };
        let i = n.0;
        got[i].push((n.1, rest.into()));
        if got[i].len() < asks[i].urls.len() { continue }
        let bad = got[i].iter().find(|(_, r)| { let f: Vec<&str> = r.split('\t').collect(); f.first() != Some(&"200") || f.get(3).is_some_and(|x| !x.trim().is_empty()) });
        let file = |k: usize| if k == 0 { outs[i].clone() } else { format!("{}.b", outs[i]) };
        let line = match bad {
            Some((k, r)) => { if *k > 0 { std::fs::rename(file(*k), file(0)).map_err(e)? } r }
            None => {
                let bodies: Result<Vec<Value>, _> = (0..asks[i].urls.len()).map(|k| std::fs::read(file(k)).map_err(e).and_then(|b| serde_json::from_slice(&b).map_err(|x| x.to_string()))).collect();
                if let Ok(b) = bodies { std::fs::write(file(0), answer(&asks[i], b, now(), ahead, hold).to_string()).map_err(e)? }      // what is not JSON is left as it came — the quote service refuses it
                &got[i][0].1
            }
        };
        told.write_all(format!("{t0}\t{}\t{}\t{}\t{}\n", now(), line.split('\t').next().unwrap_or(""), std::fs::metadata(file(0)).map_or(0, |m| m.len()), urls[i]).as_bytes()).map_err(e)?;      // 0 = there is no body file
        eprintln!("{i}\t{line}");
    }
    c.wait().map_err(e).map(|s| s.code().unwrap_or(1))
}

// ── on the Mac: start, measure, judge ──

const P: &str = "at-emu";
/// The operating data volume: only ever mounted read-only here.
const DATA: &str = "autotrader_data-prod";
const SVCS: [&str; 4] = ["marketdata", "rustdesk", "rustbot", "rustguard"];
/// rustbot log lines counted by name (at-runtime live.rs) — new English, old Korean.
pub const GAP: [&str; 2] = ["bar did not arrive by the deadline", "봉이 기한까지 안 옴"];
pub const CAUGHT: [&str; 2] = ["judged on a late bar", "늦게 온 봉으로 판단함"];
#[cfg(private)]
use crate::private::{SEED_ENGINE as SEED, SEED_POSITION};
/// Without the private part there is no holding to seed — `seed` refuses.
#[cfg(not(private))]
const SEED: &str = "";
#[cfg(not(private))]
const SEED_POSITION: &str = "";
/// Time before the close (for the quote service to fill missing bars and for trading to start)
const LEAD_S: f64 = 240.0;

/// day = midnight (daily and 2h bars together) · hold = the Binance daily bar comes out this much late · lag, store = failed when over this (seconds; bars are asked for 8 s after the close) · gaps = must there be bars that did not come by the deadline (if so, they must be judged again once they came) · seed = plants a holding that reaches its 20-day time stop at midnight · off = when the trading program is switched off and on (seconds from the close) · stocks = the close is the moment a stock market's daily bar is final, one rehearsal per market with a registered symbol or an engine
pub struct Case { pub name: &'static str, pub day: bool, pub stocks: bool, pub hold: f64, pub lag: f64, pub store: Option<f64>, pub gaps: bool, pub seed: bool, pub off: Option<(f64, f64)>, pub after: f64 }
pub const CASES: [Case; 6] = [
    Case { name: "daily", day: true, stocks: false, hold: 0.0, lag: 12.0, store: Some(12.0), gaps: false, seed: true, off: None, after: 100.0 },
    Case { name: "bar2h", day: false, stocks: false, hold: 0.0, lag: 12.0, store: None, gaps: false, seed: false, off: None, after: 60.0 },
    Case { name: "daily_late", day: true, stocks: false, hold: 12.0, lag: 20.0, store: Some(16.0), gaps: false, seed: true, off: None, after: 100.0 },
    Case { name: "daily_missing", day: true, stocks: false, hold: 90.0, lag: 26.0, store: None, gaps: true, seed: true, off: None, after: 140.0 },
    Case { name: "daily_guard", day: true, stocks: false, hold: 0.0, lag: 12.0, store: Some(12.0), gaps: false, seed: true, off: Some((-20.0, 100.0)), after: 200.0 },
    Case { name: "stocks", day: false, stocks: true, hold: 0.0, lag: 12.0, store: None, gaps: false, seed: false, off: None, after: WALLET_S + 30.0 },
];
/// How long after a stock bar is final the wallet may be written. Measured 2026-12-29: 10.9 s, as in operation the day before (11 s) = 12 symbols asked one after another (0.5-1.4 s each) while day.rs looks every 10 s and at-bot every 0.5 s.
/// The rest is one full minute of the door: our share of the source is 12 requests a minute (door.rs 60 × share 0.4 × half), so anything else asked in the minute before pushes the last symbol into the next one. 10 + 60 + 10 + 1, rounded up.
const WALLET_S: f64 = 90.0;

/// The next close to come. 2h bars = one that is not midnight.
pub fn boundary(day: bool, now: f64) -> f64 {
    let next = |s: f64| (now / s).floor() * s + s;
    if day { return next(86400.0) }
    let b = next(7200.0);
    if b % 86400.0 == 0.0 { b + 7200.0 } else { b }
}

/// The next time a daily bar of this calendar is final: (its day, that instant in ms).
pub fn next_final(c: &dyn Calendar, ms: i64) -> Res<(i64, i64)> {
    let d = c.last_done(ms);
    (d + 1..d + 32).find_map(|d| Some((d, c.session(d)?.1 + c.final_after()))).ok_or_else(|| format!("no open day in the month after {} — look at the calendar", iso(d)))
}

/// Stock engines that are on, by market; a market with registered symbols and no engine is there with none. Second = what cannot be rehearsed: a failure, never a skip.
pub fn markets(specs: &[Value], listed: &[(Place, String)]) -> (BTreeMap<Place, Vec<Value>>, Vec<String>) {
    let (mut by, mut bad) = (listed.iter().map(|x| (x.0, vec![])).collect::<BTreeMap<Place, Vec<Value>>>(), vec![]);
    let stock = |v: &Value| !v["market"].is_null() || v["strategy"].as_str().and_then(at_engines::registry::find).is_some_and(|s| s.daily.is_some());
    for v in specs.iter().filter(|v| stock(v) && v["runtime"].as_str().is_none_or(|r| r == "rust")) {
        match Place::ALL.iter().find(|p| p.stocks().is_some() && v["market"] == p.id().venue) {
            Some(p) => by.entry(*p).or_default().push(v.clone()),
            None => bad.push(format!("{}: the stock calendar of market {} is not in the list of quote sources (at-data venue.rs), so it cannot be rehearsed", v["name"], v["market"])),
        }
    }
    if by.is_empty() && bad.is_empty() { bad.push("no registered stock and no stock engine that is on — nothing was looked at".into()) }
    (by, bad)
}

/// One stock engine around one session. before = the days on its curve when the copy was taken, want = the days it must gain (the last one = this session), needs = the symbols it reads, fills = the ledger's copy of the trades (day, symbol, side, dollars), wrote = when the wallet was written (seconds after the bar was final).
#[derive(Clone, Default)]
pub struct Stock { pub name: String, pub before: Vec<String>, pub want: Vec<String>, pub wallet: Value, pub ready: Value, pub status: Value, pub needs: Vec<String>, pub fills: Vec<(String, String, String, f64)>, pub wrote: f64 }

/// In a container: print a file as it is, or null when it is not there.
const ONE: &str = "one() { if [ -e \"$1\" ]; then cat \"$1\"; else echo null; fi; };";
fn text<'a>(v: &'a Value, k: &str) -> Res<&'a str> { v[k].as_str().ok_or_else(|| format!("{}: the spec has no {k}", v["name"])) }

fn curve(wallet: &Value) -> Vec<String> { wallet["equity_curve"].as_array().into_iter().flatten().map(|x| x[0].as_str().unwrap_or("no date").into()).collect() }
/// The sessions after the last day on the curve, up to `day`. An empty curve starts with the session before: that one is over when the copy comes up.
pub fn gains(c: &dyn Calendar, before: &[String], day: i64) -> Vec<String> {
    let all: Vec<String> = (day - 400..=day).filter(|d| c.session(*d).is_some()).map(iso).collect();
    let from = before.last().map_or(all.len().saturating_sub(2), |l| all.partition_point(|d| d <= l));
    all[from..].to_vec()
}
fn judge_stock(s: &Stock, files: &Files) -> Vec<String> {
    let (n, day, mut bad) = (&s.name, s.want.last().cloned().unwrap_or_default(), vec![]);
    bad.extend(seat(n, &s.status));
    let days = curve(&s.wallet);
    let got = days.strip_prefix(&s.before[..]);
    if got != Some(&s.want[..]) || s.want.is_empty() { bad.push(format!("{n}: the wallet must move on by the trading days {:?} — {}", s.want, got.map_or("earlier records changed".into(), |g| format!("really {g:?}")))) }
    if !(0.0..=WALLET_S).contains(&s.wrote) { bad.push(format!("{n}: the wallet was saved {:.1} s after the close was final — must be 0~{WALLET_S:.0} s", s.wrote)) }
    if s.needs.is_empty() { bad.push(format!("{n}: the spec has no symbols")) }
    bad.extend(s.needs.iter().filter(|x| !files.contains_key(*x)).map(|x| format!("{n}: nothing fetches {x} — it is not in the quote registry")));
    if s.ready["until"] != day.as_str() { bad.push(format!("{n}: the ready signal is not {day} but {}", s.ready["until"])) }
    let orders: Vec<_> = s.wallet["trades"].as_array().into_iter().flatten().map(|t| (t["date"].as_str().unwrap_or("").to_string(), t["ticker"].as_str().unwrap_or("").to_string(), t["side"].as_str().unwrap_or("").to_string(), t["delta_usd"].as_f64().unwrap_or(f64::NAN).abs())).collect();
    if !s.wallet["trades"].is_array() || orders != s.fills { bad.push(format!("{n}: the ledger's {} fills differ from the wallet's {}", s.fills.len(), orders.len())) }
    let once: BTreeSet<_> = s.fills.iter().map(|f| (&f.0, &f.1, &f.2)).collect();
    if once.len() != s.fills.len() { bad.push(format!("{n}: the same order is written twice (of {} lines, {} are different)", s.fills.len(), once.len())) }
    bad
}

/// Registered stock symbol, as its source writes it → (last day of its daily file, how often the store has the session's bar).
type Files = BTreeMap<String, (String, usize)>;
/// What was measured. day·files = the rehearsed stock session and what it left behind, seats = engine state files (without stocks), store = when daily bars were stored (seconds from the close), slow = how far the exchange's latest answer at the close went over 1 s (seconds), samples = Korea premium engine → number of samples after the close per coin, trades = (engine, symbol, reason, time closed — seconds from the close)
#[derive(Default)]
pub struct Facts { pub at: f64, pub seats: Vec<(String, i64, Value)>, pub store: Vec<f64>, pub samples: BTreeMap<String, BTreeMap<String, usize>>, pub trades: Vec<(String, String, String, f64)>, pub lag: BTreeMap<String, f64>, pub slow: f64, pub gaps: usize, pub caught: usize, pub errors: Vec<String>, pub day: String, pub files: Files, pub stocks: Vec<Stock> }

/// The line an engine logs after each bar decision → (engine, seconds after the close, as written). The Korean one is how it was logged before M106 — the last day of logs still has it.
pub fn lag(line: &str) -> Option<(&str, &str)> {
    let cut = |start, mid, end| line.split_once(start).and_then(|x: (&str, &'_ str)| x.1.split_once(mid)).map(|(n, t)| (n, t.trim_end_matches(end)));
    cut("bar decision done ", ": ", " s after the close").or_else(|| cut("봉 판단 끝 ", ": 마감부터 ", "초"))
}
/// From the record of what was asked (asked.tsv): how far the latest answer for bars asked within 20 s after the close went over 1 s. An error when no bar was asked for.
pub fn slow(asked: &str, at: f64) -> Res<f64> {
    let mut all = vec![];
    for l in asked.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let [Ok(a), Ok(b)] = [f[0], f.get(1).unwrap_or(&"")].map(|x| x.parse::<f64>().map(|x| x / 1e3)) else { return Err(format!("line of the request record {l}")) };
        if (at..at + DEADLINE).contains(&a) && f.last().is_some_and(|u| u.contains("/klines?") || u.contains("candles?")) { all.push(b - a - 1.0) }
    }
    all.into_iter().reduce(f64::max).map(|x| x.max(0.0)).ok_or("no record of a bar asked for after the close".into())
}
/// How long an engine waits for a bar (seconds)
const DEADLINE: f64 = at_runtime::store::LATE_WAIT_MS as f64 / 1e3;

/// What is wrong with an engine that should be running under the trading program.
fn seat(name: &str, v: &Value) -> Option<String> {
    if v.is_null() { return Some(format!("{name}: no status file")) }
    (v["owner"] != "rust" || v["state"] != "running" || !v["fault"].is_null()).then(|| format!("{name}: {} · {} · {}", v["owner"], v["state"], v["fault"]))
}

pub fn judge(c: &Case, f: &Facts) -> Vec<String> {
    let mut bad = vec![];
    // Only our own time is measured: the exchange's delay is allowed for, but no further than the engine's deadline
    let give = |lim: f64| lim.max((lim + f.slow).min(DEADLINE));
    if f.seats.is_empty() { bad.push("not one engine state".into()) }
    for (name, bar, v) in &f.seats {
        bad.extend(seat(name, v));
        if v.is_null() || f.at % *bar as f64 != 0.0 { continue }                                     // not a bar that closes at this time
        if v["last_bar"].as_f64().map(|b| b * *bar as f64) != Some(f.at) { bad.push(format!("{name}: did not judge this close (last bar {})", v["last_bar"])); continue }
        if c.off.is_some() { continue }                                               // a bar seen after starting again past the close has no time taken
        match f.lag.get(name) { None => bad.push(format!("{name}: no time taken for the decision")), Some(s) if *s > give(c.lag) => bad.push(format!("{name}: decision done {s:.1} s > {:.1} s", give(c.lag))), _ => {} }
    }
    if let Some(lim) = c.store { match f.store.iter().copied().fold(f64::NAN, f64::max) { m if m.is_nan() => bad.push("no stored daily bars".into()), m if m > give(lim) => bad.push(format!("daily bars stored {m:.1} s > {:.1} s", give(lim))), _ => {} } }
    if c.gaps != (f.gaps > 0) { bad.push(format!("bars missing at the deadline: {} — {}", f.gaps, if c.gaps { "the situation must have some" } else { "there must be none" })) }
    if c.gaps && f.gaps > 0 && f.caught == 0 { bad.push("not judged again on the late bar".into()) }
    if c.day {      // midnight is a 4h boundary too
        if f.samples.is_empty() { bad.push("not one kimp sample".into()) }
        for (e, s) in &f.samples { if s.len() < 6 || s.values().any(|n| *n != 1) { bad.push(format!("{e}: there must be one 4-hour sample for each of the six coins {s:?}")) } }
    }
    let ours: Vec<_> = f.trades.iter().filter(|t| t.0 == SEED && t.2 == "time_stop").collect();
    match (c.seed, &ours[..]) {
        (true, [t]) => if let Some((_, on)) = c.off.filter(|o| t.3 >= o.1) { bad.push(format!("the second program should have closed it: closed {:.0} s after the close (the trading program came back at {on} s)", t.3)) },
        (true, l) => bad.push(format!("the planted holding must be closed once for its age: {} times {:?}", l.len(), f.trades)),
        (false, l) if !l.is_empty() => bad.push(format!("a close that should not be {l:?}")),
        _ => {}
    }
    if c.stocks && f.files.is_empty() { bad.push("not one registered stock".into()) }
    for (sym, (to, bars)) in &f.files {
        if *to != f.day { bad.push(format!("the daily bar file of {sym} goes not to {} but to {to}", f.day)) }
        if *bars != 1 { bad.push(format!("{sym} the store has {bars} bars of {}", f.day)) }
    }
    bad.extend(f.stocks.iter().flat_map(|s| judge_stock(s, &f.files)));
    if let Some(e) = f.errors.first() { bad.push(format!("{} error lines: {}", f.errors.len(), e.chars().take(200).collect::<String>())) }
    bad
}

/// Before anything is done: is all that the four services mount a temp volume, and is their image the emulator's? If the override did not take, they would write to the operating ledger, and cleaning up (down -v) would delete the operating volumes → one difference and it stops.
pub fn safe(cfg: &Value) -> Res<()> {
    let all = cfg["volumes"].as_object().filter(|v| !v.is_empty()).ok_or("could not read the list of volumes")?;
    if let Some((k, v)) = all.iter().find(|(_, v)| !v["name"].as_str().is_some_and(|n| n.starts_with("at_emu_"))) { return Err(format!("volume {k} is not a temporary one: {}", v["name"])) }
    for s in SVCS {
        let v = &cfg["services"][s];
        if v["image"] != P || v["environment"]["LD_PRELOAD"].is_null() { return Err(format!("{s}: the emulator settings do not take")) }
        for m in v["volumes"].as_array().ok_or_else(|| format!("{s}: could not read the volumes"))? {
            let name = m["source"].as_str().and_then(|n| cfg["volumes"][n]["name"].as_str()).unwrap_or("");
            if !name.starts_with("at_emu_") { return Err(format!("{s}: volume {m} is not a temporary one")) }
        }
        for k in ["DISCORD_WEBHOOK_URL", "DISCORD_BOT_TOKEN"] { if v["environment"][k].as_str().is_some_and(|x| !x.is_empty()) { return Err(format!("{s}: an alert key got in")) } }
    }
    Ok(())
}

/// Plants in the copy a holding that reaches its 20-day time stop at the close (stop and target out of reach).
pub fn seed(dir: &Path, at: f64) -> Res<()> {
    let e = |e: rusqlite::Error| format!("planting the holding: {e}");
    if SEED.is_empty() { return Err("planting the holding: this build has no strategy to plant (built without the private part)".into()) }
    let (usd, px, day) = (30.0, 45_000.0, at_runtime::replay::iso_naive(((at - 20.0 * 86400.0) * 1e6) as i64));
    let c = rusqlite::Connection::open(dir.join("trades.db")).map_err(e)?;
    let n: i64 = c.query_row("SELECT COUNT(*) FROM open_positions WHERE engine = ?", [SEED], |r| r.get(0)).map_err(e)?;
    if n > 0 { return Err(format!("the copy already holds {SEED} — without planting, that one cannot be used for the check")) }
    let st = json!({"coin": "BTC", "entry_fee_usd": usd * 0.001, "entry_price": px, "entry_time": day, "futures_position_id": "", "position_id": SEED_POSITION, "quantity": usd / px, "side": "long", "size_usd": usd, "stop": 1.0, "tp": 1e9});
    c.execute("INSERT INTO open_positions (position_id, engine, symbol, trade_type, size_usd, opened_at, sector, engine_state) VALUES (?, ?, 'BTC', 'directional', ?, ?, 'breakout', ?)", rusqlite::params![SEED_POSITION, SEED, usd, day, st.to_string()]).map_err(e)?;
    let (p, key) = (rusqlite::Connection::open(dir.join("paper_state.db")).map_err(e)?, format!("paper_spot_binance:{SEED}"));
    let s: String = p.query_row("SELECT state_json FROM paper_state WHERE state_key = ?", [&key], |r| r.get(0)).map_err(e)?;
    let mut w: Value = serde_json::from_str(&s).map_err(|x| format!("{key}: {x}"))?;
    let have = |w: &Value, k: &str| w["balances"][k].as_f64();
    let usdt = have(&w, "USDT").filter(|u| *u > usd * 1.001).ok_or_else(|| format!("{key}: no money to plant"))?;
    let btc = have(&w, "BTC").unwrap_or(0.0);      // a coin that was not there = 0
    (w["balances"]["USDT"], w["balances"]["BTC"]) = (json!(usdt - usd * 1.001), json!(btc + usd / px));
    // The wallet is written in two files — changing one alone would make the restart pick the other
    let now = at_runtime::replay::iso_naive((now_s() * 1e6) as i64);
    for (c, t) in [(&p, "paper_state"), (&c, "wallet_copy")] {
        let n = c.execute(&format!("UPDATE {t} SET state_json = ?, updated_at = ? WHERE state_key = ?"), rusqlite::params![w.to_string(), now, key]).map_err(e)?;
        if n > 1 || (n == 0 && t == "paper_state") { return Err(format!("{t}: {n} lines of {key}")) }
    }
    Ok(())
}

/// Load test: copies the operating specs (without the two-market engine, listings, stocks and manual orders) in turn, n of them. Only name and wallet differ — each holds its own ledger, seats and limits like a real engine.
pub fn copies(specs: &[Value], n: usize) -> Res<Vec<(String, String)>> {
    let from: Vec<(&str, String)> = specs.iter().filter(|v| v["strategy"].as_str().and_then(at_engines::registry::find).and_then(|s| s.feed).is_some_and(|f| f.stored()))
        .filter_map(|v| Some((v["name"].as_str()?, v.to_string()))).collect();
    if from.is_empty() { return Err("no spec to copy".into()) }
    Ok((0..n).map(|i| { let (name, text) = &from[i % from.len()]; let new = format!("{name}_x{i}"); (new.clone(), text.replace(name, &new)) }).collect())
}

/// A program's command with more spec files at the end of its `--specs`.
pub fn longer(cmd: &Value, paths: &str) -> Res<Value> {
    let mut cmd = cmd.clone();
    let at = cmd.as_array().and_then(|c| c.iter().position(|x| x == "--specs")).ok_or("--specs not found")? + 1;
    cmd[at] = json!(format!("{}{paths}", cmd.get(at).and_then(Value::as_str).ok_or("--specs has no value")?));
    Ok(cmd)
}
/// Engines that are on and not in the command. None at all = the file laid over the config switched nothing on.
pub fn unlisted(specs: &[Value], cmd: &Value) -> Res<Vec<String>> {
    let text = cmd.to_string();
    let l: Vec<String> = specs.iter().filter(|v| v["runtime"] == "rust").filter_map(|v| v["name"].as_str()).filter(|n| !text.contains(&format!("/{n}.spec.json"))).map(String::from).collect();
    if l.is_empty() { Err("the file of with= switches no engine on".into()) } else { Ok(l) }
}
/// config.yaml with the file laid in, for the copy only (tables merge; a key both set is an error, as everywhere). Read back to be sure.
pub fn laid(config: &Path, with: &Path) -> Res<String> {
    let mut v = at_runtime::yaml::read(config)?;
    at_runtime::yaml::merge(&mut v, at_runtime::yaml::read(with)?, "").map_err(|e| format!("{}: {e}", with.display()))?;
    fn lines(v: &Value, pad: usize) -> String {      // our reader knows tables by lines and JSON for the rest
        v.as_object().into_iter().flatten().map(|(k, x)| if x.as_object().is_some_and(|o| !o.is_empty()) { format!("{:pad$}{k}:\n{}", "", lines(x, pad + 2)) } else { format!("{:pad$}{k}: {x}\n", "") }).collect()
    }
    let text = lines(&v, 0);
    if at_runtime::yaml::parse(&text)? != v { return Err(format!("{}: the laid-over config reads back different", with.display())) }
    Ok(text)
}

struct Emu<'a> { root: &'a Path, ops: stack::Ops<'static>, vars: Vec<(&'static str, String)>, load: usize, with: bool, over: Vec<String>, listed: Vec<(Place, String)> }
/// A stock market and the specs of its engines that are on.
type Seats<'a> = Option<(Place, &'a [Value])>;
impl Emu<'_> {
    fn dc(&self, a: &[&str]) -> Res<String> {
        let over = self.over.iter().flat_map(|f| ["-f", f.as_str()]);
        run(Command::new("docker").args(["compose", "-p", P, "--env-file", "/dev/null", "-f", "docker-compose.yml", "-f", "rust/at-ops/emu/compose.yml"]).args(over).args(a).current_dir(self.root)
            .envs([("DATA_VOLUME", "at_emu_data"), ("LOGS_VOLUME", "at_emu_logs"), ("RESULTS_VOLUME", "at_emu_results"), ("JUDGEHOME_VOLUME", "at_emu_judgehome")]).envs(self.vars.iter().map(|(k, v)| (*k, v))))
    }
    fn inside(&self, svc: &str, cmd: &str) -> Res<String> { self.ops.dk(&["exec", &format!("{P}-{svc}-1"), "sh", "-c", cmd]) }
    fn clean(&self) -> Res<()> { self.dc(&["down", "-v", "--remove-orphans", "-t", "5"]).map(|_| ()) }

    /// The specs this build makes from its config, before anything is copied. The operating volume is only read.
    fn specs(&self) -> Res<Vec<Value>> {
        stack::stream(&self.ops.dk(&["run", "--rm", "-v", &format!("{DATA}:/app/data:ro"), P, "sh", "-c", "at-bot spec --config /app/config.yaml --data /app/data --out /tmp/rust --specs-only true >&2 && cat /tmp/rust/*.spec.json"])?)
    }

    fn one(&mut self, c: &Case, stocks: Seats, out: &Path) -> Res<Facts> {
        self.ops.wait(LEAD_S / 60.0 + c.after / 60.0 + 3.0);
        if stopped() { return Err("stop signal".into()) }
        safe(&serde_json::from_str(&self.dc(&["config", "--format", "json"])?).map_err(|e| format!("wiring: {e}"))?)?;
        self.clean()?;
        let tmp = std::env::temp_dir().join(format!("at_emu_{}", std::process::id()));
        let r = self.body(c, stocks, out, &tmp);
        std::fs::remove_dir_all(&tmp).ok();      // a copy of the ledger — if it stays the verdict is the same
        let down = self.clean();
        self.over.clear();
        let f = r?;
        down.map(|_| f)
    }
    fn body(&mut self, c: &Case, stocks: Seats, out: &Path, tmp: &Path) -> Res<Facts> {
        let io = |e: std::io::Error| format!("{}: {e}", out.display());
        for d in [out, tmp] { std::fs::create_dir_all(d).map_err(io)? }
        // Ledger and wallets of now: runs the same backup command as a deploy and unpacks it
        let sched = stack::container("scheduler");
        println!("{}", self.ops.dk(&["exec", &sched, "at-jobs", "backup"])?.trim());
        let last = self.ops.dk(&["exec", &sched, "sh", "-c", "ls /app/reports/db_backup/*.tar.gz | sort | tail -1"])?;
        self.ops.dk(&["cp", "-q", &format!("{sched}:{}", last.trim()), &tmp.join("b.tar.gz").to_string_lossy()])?;
        run(Command::new("tar").args(["-xzf", "b.tar.gz", "trades.db", "paper_state.db"]).current_dir(tmp))?;
        std::fs::remove_file(tmp.join("b.tar.gz")).map_err(io)?;
        let soon = now_s() + LEAD_S + 60.0;
        let (at, day) = match stocks.and_then(|s| s.0.stocks()) { Some(s) => next_final(s.calendar(), (soon * 1e3) as i64).map(|(d, t)| (t as f64 / 1e3, d))?, None => (boundary(c.day, soon), 0) };
        if c.seed { seed(tmp, at)? }
        let before: i64 = last_trade(tmp)?;
        for v in ["data", "logs"] { self.ops.dk(&["volume", "create", "--label", &format!("com.docker.compose.project={P}"), "--label", &format!("com.docker.compose.volume={v}"), &format!("at_emu_{v}")])?; }
        // Copied without the large logs and ledgers (the ledger comes from the backup). Specs are written anew from the config of the present image
        self.ops.dk(&["run", "--rm", "-u", "0", "-v", &format!("{DATA}:/src:ro"), "-v", "at_emu_data:/app/data", "-v", &format!("{}:/in:ro", tmp.display()), P, "sh", "-c",
            "cd /src && tar -cf - --exclude='*.db' --exclude='*.db-*' --exclude='*.db.*' --exclude='*.status*.json' --exclude='*.told' --exclude=./reports --exclude=./lev1m --exclude=./spot1m --exclude=./orderbook --exclude=./liquidations --exclude=./cache --exclude=./alert_outbox --exclude=./kimp_samples . | tar -xf - -C /app/data \
             && cp /in/*.db /app/data/ && at-bot spec --config /app/config.yaml --data /app/data --out /app/data/rust --specs-only true"])?;
        if self.with { self.join(out)? }
        if self.load > 0 { self.crowd(out, tmp)? }
        let mut seats = vec![];
        for (p, v) in stocks.iter().flat_map(|(p, l)| l.iter().map(move |v| (p, v))) {
            let (name, cal) = (text(v, "name")?, p.stocks().ok_or("no stock market")?.calendar());
            let wallet = stack::stream(&self.ops.dk(&["run", "--rm", "-v", "at_emu_data:/app/data", P, "sh", "-c", &format!("cd /app; {ONE} one {}", text(v, "state_path")?)])?)?.pop().ok_or_else(|| format!("{name}: the wallet is empty"))?;
            let before = curve(&wallet);
            seats.push(Stock { name: name.into(), want: gains(cal, &before, day), before, needs: needs(v).into_iter().map(String::from).collect(), ..Default::default() });
        }
        let ahead = (at - LEAD_S - now_s()).floor();
        self.vars = vec![("EMU_AHEAD_S", format!("{ahead}")), ("EMU_HOLD_S", c.hold.to_string())];
        let left = |t: f64| t - (now_s() + ahead);                                    // seconds left until t on the moved clock
        self.dc(&["up", "-d", "--no-build", "marketdata"])?;
        let late = loop {      // trading starts after the missing bars are filled (in operation they always are)
            let late = self.inside("marketdata", "curl -fsS http://127.0.0.1:8090/status").and_then(|s| behind(&s, stocks.map(|s| (s.0, ((now_s() + ahead) * 1e3) as i64))));
            if late.as_ref().is_ok_and(Vec::is_empty) || left(at) < 60.0 || stopped() { break late? }
            crate::nap(2.0);
        };
        if !late.is_empty() { return Err(format!("the bars were not filled up to a minute before the close (what was measured is void): {} {:?}", late.len(), &late[..late.len().min(5)])) }
        println!("[{}] bars filled — {:.0} s to the close", c.name, left(at));
        self.dc(&["up", "-d", "--no-build", "rustdesk", "rustbot", "rustguard"])?;
        if let Some((off, on)) = c.off {
            let bot = format!("{P}-rustbot-1");
            crate::nap(left(at + off).max(0.0));
            self.ops.dk(&["kill", &bot])?;                                            // without a chance to save
            crate::nap(left(at + on).max(0.0));
            self.ops.dk(&["start", &bot])?;
        }
        crate::nap(left(at + c.after).max(0.0));
        if stopped() { return Err("stop signal".into()) }
        let mut f = self.facts(c, at, ahead, before, out, tmp)?;
        if let Some((p, l)) = stocks {
            (f.day, f.files) = (iso(day), self.files(p, day, tmp)?);
            for (s, v) in seats.iter_mut().zip(l) { self.stock(s, v, at - ahead, tmp)? }
        }
        f.stocks = seats;
        Ok(f)
    }
    /// What the session left behind of every registered symbol of the market. The services are stopped and the store is already in tmp.
    fn files(&self, p: Place, day: i64, tmp: &Path) -> Res<Files> {
        let open = p.stocks().ok_or("no stock market")?.calendar().session(day).ok_or("day off")?.0;
        self.listed.iter().filter(|x| x.0 == p).map(|(_, base)| {
            let (sym, key) = (p.symbol(base), p.folder());
            let file = format!("{sym}_1d.parquet");
            let to = match self.ops.dk(&["cp", "-q", &format!("{P}-rustbot-1:/app/data/ohlcv/{file}"), &tmp.join(&file).to_string_lossy()]) { Ok(_) => files_day(&tmp.join(&file)), Err(e) => { println!("{e}"); i64::MIN } };
            let bars = Store { root: tmp.join("market") }.read(&Series::new(key.0, key.1, base, "1d")?)?.iter().filter(|r| r.open_time == open).count();
            Ok((sym, (if to == i64::MIN { "unreadable".into() } else { iso(to) }, bars)))
        }).collect()
    }
    /// What one stock engine left behind. at = when its bar was final on the real clock, which the file system keeps. The services are stopped and the ledger is already in tmp.
    fn stock(&self, s: &mut Stock, v: &Value, at: f64, tmp: &Path) -> Res<()> {
        let (n, wallet) = (&s.name, text(v, "state_path")?);
        let mut got = stack::stream(&self.ops.dk(&["run", "--rm", "-v", "at_emu_data:/app/data", P, "sh", "-c", &format!("cd /app; {ONE} one {wallet}; one data/rust/{n}.ready.json; one data/rust/{n}.status.json; if [ -e {wallet} ]; then stat -c %.3Y {wallet}; else echo null; fi")])?)?.into_iter();
        let mut next = || got.next().ok_or_else(|| format!("{n}: could not read the file it left"));
        (s.wallet, s.ready, s.status, s.wrote) = (next()?, next()?, next()?, next()?.as_f64().map_or(f64::NAN, |t| t - at));
        let c = rusqlite::Connection::open(tmp.join("trades.db")).map_err(|e| format!("ledger: {e}"))?;
        let (who, e) = (text(v, "account")?, |e: rusqlite::Error| format!("{n}: fills of the ledger: {e}"));
        s.fills = c.prepare("SELECT filled_on, symbol, side, notional FROM fills WHERE account = ? ORDER BY seq").and_then(|mut q| q.query_map([who], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect()).map_err(e)?;
        Ok(())
    }
    /// Puts the copied specs in load/ of the copy volume and makes the trading program run them too. It shares a machine with the operation, so it is held to four cores and 3 GB.
    fn crowd(&mut self, out: &Path, tmp: &Path) -> Res<()> {
        let e = |e: std::io::Error| format!("load specs: {e}");
        let all = stack::stream(&self.ops.dk(&["run", "--rm", "-v", "at_emu_data:/app/data", P, "sh", "-c", "cat /app/data/rust/*.spec.json"])?)?;
        let (dir, mut paths) = (tmp.join("load"), String::new());
        std::fs::create_dir_all(&dir).map_err(e)?;
        for (n, text) in copies(&all, self.load)? { std::fs::write(dir.join(format!("{n}.spec.json")), text).map_err(e)?; paths += &format!(",/app/data/load/{n}.spec.json"); }
        self.ops.dk(&["run", "--rm", "-u", "0", "-v", "at_emu_data:/app/data", "-v", &format!("{}:/in:ro", dir.display()), P, "cp", "-r", "/in", "/app/data/load"])?;
        let cfg = self.wired()?;
        self.lay(out, "load", json!({"rustbot": {"command": longer(&cfg["services"]["rustbot"]["command"], &paths)?, "cpus": 4, "mem_limit": "3g"}}))
    }
    fn wired(&self) -> Res<Value> { serde_json::from_str(&self.dc(&["config", "--format", "json"])?).map_err(|e| format!("wiring: {e}")) }
    /// One more compose file on top, for this case only.
    fn lay(&mut self, out: &Path, name: &str, services: Value) -> Res<()> {
        let f = out.join(format!("{name}.json"));
        std::fs::write(&f, json!({"services": services}).to_string()).map_err(|e| format!("{}: {e}", f.display()))?;
        self.over.push(f.to_string_lossy().into_owned());
        Ok(())
    }
    /// with= : the engines the copy's config has on and docker-compose.yml does not list yet join the three programs that read `--specs`.
    fn join(&mut self, out: &Path) -> Res<()> {
        let cfg = self.wired()?;
        let new = unlisted(&stack::stream(&self.ops.dk(&["run", "--rm", "-v", "at_emu_data:/app/data", P, "sh", "-c", "cat /app/data/rust/*.spec.json"])?)?, &cfg["services"]["rustbot"]["command"])?;
        println!("engines that run in addition through with=: {}", new.join(" · "));
        let paths: String = new.iter().map(|n| format!(",/app/data/rust/{n}.spec.json")).collect();
        let l = ["rustbot", "rustguard", "rustdesk"].iter().map(|s| Ok((s.to_string(), json!({"command": longer(&cfg["services"][*s]["command"], &paths)?})))).collect::<Res<serde_json::Map<String, Value>>>()?;
        self.lay(out, "with", l.into())
    }
    fn facts(&self, c: &Case, at: f64, ahead: f64, before: i64, out: &Path, tmp: &Path) -> Res<Facts> {
        let mut f = Facts { at, ..Default::default() };
        let since = at_runtime::replay::iso_naive(((at - ahead) * 1e6) as i64);
        for s in SVCS {
            let o = Command::new("docker").args(["logs", "-t", &format!("{P}-{s}-1")]).stdin(Stdio::null()).output().map_err(|e| format!("docker: {e}"))?;
            if !o.status.success() { return Err(format!("{s}: could not read the log")) }
            let text = String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned();
            std::fs::write(out.join(format!("{s}.log")), &text).map_err(|e| format!("{s}.log: {e}"))?;
            let after = text.lines().filter(|l| l.get(..19).is_some_and(|t| *t >= since[..19])).collect::<Vec<_>>().join("\n");
            // the line each engine leaves (an engine that looks every 5 seconds does not write the time taken into its state file)
            for l in after.lines().filter(|_| s == "rustbot") { if let Some((n, t)) = lag(l) { f.lag.insert(n.into(), t.parse().map_err(|_| format!("could not read the time taken: {l}"))?); } }
            let has = |l: &&str, w: [&str; 2]| w.iter().any(|w| l.contains(w));      // old Korean lines stay in the last day of logs
            f.gaps += after.lines().filter(|l| has(l, GAP)).count();
            f.caught += after.lines().filter(|l| has(l, CAUGHT)).count();
            f.errors.extend(stack::errors(&after).into_iter().filter(|l| !has(l, GAP)).map(|l| format!("{s} {l}")));
        }
        let asked = self.inside("marketdata", "cat /app/logs/emu_curl.tsv")?;
        std::fs::write(out.join("asked.tsv"), &asked).map_err(|e| format!("asked.tsv: {e}"))?;
        if !c.stocks { f.slow = slow(&asked, at)? }      // a stock session ends between two coin bars: nobody asks for one then
        for v in stack::stream(&self.inside("rustdesk", "cd /app/data && cat $(find rust manual load -name '*.spec.json' 2>/dev/null) && cat $(find rust manual load -name '*.status.json' 2>/dev/null)")?)? {
            if let (Some(n), Some(b)) = (v["name"].as_str(), v["bar_seconds"].as_i64()) { if v["runtime"].as_str().is_none_or(|r| r == "rust") { f.seats.push((n.into(), b, Value::Null)) } continue }
            if let Some(x) = v["engine"].as_str().and_then(|n| f.seats.iter_mut().find(|x| x.0 == n)) { x.2 = v }
        }
        f.seats.retain(|x| x.2["equity"] != true);
        for l in self.inside("rustbot", "cd /app/data; [ ! -d kimp_samples ] || grep -H . kimp_samples/*.jsonl")?.lines() {
            let (p, j) = l.split_once(".jsonl:").ok_or_else(|| format!("sample line {l}"))?;
            let v: Value = serde_json::from_str(j).map_err(|e| format!("sample {p}: {e}"))?;
            let (t, coin) = (at_runtime::replay::parse_iso(v["t"].as_str().ok_or("a sample has no time")?)?, v["coin"].as_str().ok_or("a sample has no coin")?);
            if t as f64 / 1e6 >= at { *f.samples.entry(p.trim_start_matches("kimp_samples/").into()).or_default().entry(coin.into()).or_default() += 1 }
        }
        if self.load > 0 { println!("[load {}] trading program: memory at most {} · CPU {}", self.load, self.inside("rustbot", "cat /sys/fs/cgroup/memory.peak")?.trim(), self.inside("rustbot", "head -1 /sys/fs/cgroup/cpu.stat; grep throttled_usec /sys/fs/cgroup/cpu.stat")?.trim().replace('\n', " ")) }
        let day = &at_runtime::replay::iso_naive(((at - 86400.0) * 1e6) as i64)[..10];
        self.dc(&["stop", "-t", "20", "rustbot", "rustguard", "rustdesk"])?;
        let bot = format!("{P}-rustbot-1");
        for x in ["trades.db", "trades.db-wal", "trades.db-shm"] { std::fs::remove_file(tmp.join(x)).ok(); }      // the copy planted before — fine if there is none
        self.ops.dk(&["cp", "-q", &format!("{bot}:/app/data/market"), &tmp.join("market").to_string_lossy()])?;
        // If -wal is still there after closing, everything can be read only with it
        for x in ["trades.db", "trades.db-wal", "trades.db-shm"] { if let Err(e) = self.ops.dk(&["cp", "-q", &format!("{bot}:/app/data/{x}"), &tmp.join(x).to_string_lossy()]) { if x == "trades.db" { return Err(e) } } }
        let c = rusqlite::Connection::open(tmp.join("trades.db")).map_err(|e| format!("ledger: {e}"))?;
        let mut q = c.prepare("SELECT engine, symbol, metadata, closed_at FROM trades WHERE id > ?").map_err(|e| format!("ledger: {e}"))?;
        let rows = q.query_map([before], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?))).and_then(|r| r.collect::<Result<Vec<(String, String, _, _)>, _>>()).map_err(|e| format!("ledger: {e}"))?;
        for (e, s, m, t) in rows {
            let m = m.unwrap_or_default();
            let why = ["time_stop", "stop_loss", "take_profit"].iter().find(|w| m.contains(*w)).map_or(m.chars().take(80).collect(), |w| w.to_string());
            f.trades.push((e, s, why, at_runtime::replay::parse_iso(&t)? as f64 / 1e6 - at));
        }
        let mut each = String::new();
        for m in ls(&tmp.join("market/binance"))? { for coin in ls(&m)? {
            let p = coin.join(format!("1d/day/{day}.parquet"));
            if !p.exists() { continue }
            let mut c = at_runtime::data::read_cols(&p, &["open_time", "ingested_at"])?;
            let (ing, open) = (c.remove(1).i()?, c.remove(0).i()?);
            for s in open.iter().zip(&ing).filter(|x| *x.0 == (at as i64 - 86400) * 1000).map(|x| *x.1 as f64 / 1e3 - at) { each += &format!("{s:.2}\t{}\n", p.strip_prefix(tmp).unwrap_or(&p).display()); }
            f.store.extend(open.iter().zip(&ing).filter(|x| *x.0 == (at as i64 - 86400) * 1000).map(|x| *x.1 as f64 / 1e3 - at));
        } }
        std::fs::write(out.join("stored.tsv"), each).map_err(|e| format!("stored.tsv: {e}"))?;
        Ok(f)
    }
}
fn last_trade(dir: &Path) -> Res<i64> { rusqlite::Connection::open(dir.join("trades.db")).and_then(|c| c.query_row("SELECT COALESCE(MAX(id), 0) FROM trades", [], |r| r.get(0))).map_err(|e| format!("copy of the ledger: {e}")) }
/// Coin series not yet filled on the moved clock, and with stocks = (stock market, ms now) the series of that market. Automatic registrations no engine uses (auto) may be without a single bar.
pub fn behind(status: &str, stocks: Option<(Place, i64)>) -> Res<Vec<String>> {
    let v: Value = serde_json::from_str(status).map_err(|e| format!("state of the quotes: {e}"))?;
    let l = v.as_array().filter(|l| !l.is_empty()).ok_or("state of the quotes: no series")?;
    l.iter().filter_map(|x| {
        if let Some(p) = Place::ALL.iter().find(|p| p.stocks().is_some() && x["venue"] == p.folder().0) {
            let need = stocks.filter(|s| s.0 == *p && x["auto"] != true).and_then(|s| { let c = p.stocks()?.calendar(); c.session(c.last_done(s.1)) });
            return need.filter(|n| x["last_closed"].as_i64() < Some(n.0)).map(|_| Ok(format!("{} {}", x["inst_id"].as_str().unwrap_or("?"), x["tf"].as_str().unwrap_or("?"))))
        }
        let step = x["tf"].as_str().and_then(step_of).unwrap_or(DAY_MS) as f64 / 1e3;
        let ok = match x["lag_s"].as_f64() { Some(s) => s <= step + 30.0, None => x["auto"] == true };
        (!ok).then(|| Ok(format!("{} {}", x["inst_id"].as_str().unwrap_or("?"), x["tf"].as_str().unwrap_or("?"))))
    }).collect()
}

/// Returns = the list of failures.
pub fn go(root: &Path, names: &[String]) -> Res<Vec<String>> {
    let (with, names): (Vec<String>, Vec<String>) = names.iter().cloned().partition(|n| n.starts_with("with="));
    if with.len() > 1 { return Err("only one with=<file>".into()) }
    let conf = with.first().map(|w| laid(&root.join("config.yaml"), Path::new(&w[5..]))).transpose()?;
    let names = &names[..];
    let load = match names { [a] if a.starts_with("load=") => a[5..].parse::<usize>().ok().filter(|n| *n > 0).ok_or("load=<number of engines>")?, _ => 0 };
    let names = if load > 0 { &[] } else { names };
    let pick: Vec<&Case> = match names { [] => vec![&CASES[0]], [a] if a == "all" => CASES.iter().collect(), l => l.iter().map(|n| CASES.iter().find(|c| c.name == n).ok_or_else(|| format!("situations = {} · all", CASES.iter().map(|c| c.name).collect::<Vec<_>>().join(" · ")))).collect::<Res<_>>()? };
    let ops = stack::Ops::new(root.into());
    ops.dk(&["build", "-q", "--target", "emu", "-t", P, "."])?;
    if let Some(text) = &conf {      // the same image with that config in it
        let d = std::env::temp_dir().join(format!("at_emu_with_{}", std::process::id()));
        std::fs::create_dir_all(&d).and_then(|_| std::fs::write(d.join("config.yaml"), text)).and_then(|_| std::fs::write(d.join("Dockerfile"), format!("FROM {P}\nCOPY config.yaml /app/config.yaml\n"))).map_err(|e| format!("{}: {e}", d.display()))?;
        let r = ops.dk(&["build", "-q", "-t", P, &d.to_string_lossy()]);
        std::fs::remove_dir_all(&d).ok();      // our own temporary copy
        r?;
    }
    let (mut emu, mut bad) = (Emu { root, ops, vars: vec![], load, with: conf.is_some(), over: vec![], listed: vec![] }, vec![]);
    let mut runs: Vec<(&Case, Seats, String)> = vec![];
    if pick.iter().any(|c| c.stocks) { emu.listed = registered_stocks(&root.join("config/instruments.yaml"))? }
    let by = if pick.iter().any(|c| c.stocks) { let (by, no) = markets(&emu.specs()?, &emu.listed); bad.extend(no.into_iter().map(|b| format!("stocks: {b}"))); by } else { BTreeMap::new() };
    for c in pick { if c.stocks { runs.extend(by.iter().map(|(p, l)| (c, Some((*p, &l[..])), format!("{}_{}", c.name, p.folder().0)))) } else { runs.push((c, None, c.name.into())) } }
    for (c, stocks, name) in runs {
        let out = root.join("results/clock_emu").join(format!("{}{}", if load > 0 { format!("load{load}") } else { name.clone() }, if conf.is_some() { "_with" } else { "" }));
        let l = match emu.one(c, stocks, &out) {
            Ok(f) => {
                if let Some((p, _)) = stocks { println!("[{name}] up to {}: {}", f.day, [format!("registered symbols {}", f.files.len()), format!("{} engines {}", p.id().venue, f.stocks.len())].into_iter().chain(f.stocks.iter().map(|s| format!("{} wallet saved {:.1} s after the close was final (symbols {} · fills {})", s.name, s.wrote, s.needs.len(), s.fills.len()))).collect::<Vec<_>>().join(" · ")) }
                let lag = f.lag.values().copied().fold(f64::NAN, f64::max);
                println!("[{name}] engines {} · decision done at most {lag:.1} s · daily bars stored at most {:.1} s ({}) · the exchange was late by {:.1} s · bars that never came {} · closes {:?} · errors {}", f.seats.len(), f.store.iter().copied().fold(f64::NAN, f64::max), f.store.len(), f.slow, f.gaps, f.trades, f.errors.len());
                judge(c, &f)
            }
            Err(e) => vec![format!("could not measure — {e}")],
        };
        println!("[{name}] {}", if l.is_empty() { "pass".into() } else { l.join(" / ") });
        bad.extend(l.into_iter().map(|b| format!("{name}: {b}")));
        if stopped() { break }
    }
    Ok(bad)
}
