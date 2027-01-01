//! Fetching the data a replay needs — this file is the only place that calls for it. at-jobs does the fetching (the same code as the parity watch).
//!   at-jobs replaydata <strategy> <start date>                      that strategy's bars, funding, 1m bars and listing records up to now
//!   at-jobs replaydata kimp-windows XRP:start:end,…          1-minute bars of the premium pair's transfer windows
//! What exchanges cannot send again (daily bars of stocks · records of detected listings · margin tier tables) has its original in the operating volume, so it is taken from the container.
use super::DAY_US;
use crate::{run, Res};
use at_engines::registry::Feed;
use at_runtime::data::read_cols;
use at_runtime::replay::parse_iso;
use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[cfg(private)]
use crate::private::LOGS;
#[cfg(not(private))]
const LOGS: &[&str] = &[];      // signal logs of private strategies
const MIN: i64 = 60_000_000;

/// The lines of the fetch that say something about the data (at-jobs replay_data.rs WARN).
pub fn told(out: &str) -> Vec<String> { out.lines().filter(|l| l.starts_with(at_jobs::replay_data::WARN)).map(String::from).collect() }
fn fetch(root: &Path, data: &Path, a: &str, b: &str) -> Res<Vec<String>> {
    let bot = super::run::build(root, "at-jobs")?;
    run(Command::new(bot).args(["replaydata", a, b]).current_dir(root).env("AT_DATA_ROOT", data)).map(|o| told(&o))
}
/// The first name ours has and the new table lacks, or has with nothing of the kind in it. Lists may get shorter (an exchange changes its tiers), not empty.
fn lost(new: &Value, old: &Value, at: &str) -> Option<String> {
    if old.is_null() { return None }
    if std::mem::discriminant(new) != std::mem::discriminant(old) || old.as_array().is_some_and(|o| !o.is_empty()) && new.as_array().is_some_and(Vec::is_empty) { return Some(at.into()) }
    let Value::Object(o) = old else { return None };
    o.iter().find_map(|(k, v)| { let at = format!("{at}/{k}"); match new.get(k) { Some(n) => lost(n, v, &at), None => Some(at) } })
}
/// Replaces a file with the one from the container. Refused when its history is shorter — copying everything once cut the Mac's long histories in 115 files (12-23).
pub fn take(new: &Path, old: &Path) -> Res<()> {
    let io = |e: std::io::Error| format!("{}: {e}", old.display());
    let bars = new.extension().is_some_and(|x| x == "parquet");
    if bars && times(new)?.is_empty() { return Err(format!("{}: the bar file received is empty — not put in place", old.display())) }
    if old.exists() && new.extension().is_some_and(|x| x == "json") {      // written anew each time, so its size says nothing
        let read = |f: &Path| -> Res<Value> { serde_json::from_slice(&std::fs::read(f).map_err(io)?).map_err(|e| format!("{}: not readable, not written over: {e}", f.display())) };
        if let Some(k) = lost(&read(new)?, &read(old)?, "") { return Err(format!("{}: what came from operation has no {k} — not written over", old.display())) }
    } else if old.exists() {
        let shorter = if bars {
            let (n, o) = (times(new)?, times(old)?);
            n.len() < o.len() || n.iter().min() > o.iter().min() || n.iter().max() < o.iter().max()
        } else { std::fs::metadata(new).map_err(io)?.len() < std::fs::metadata(old).map_err(io)?.len() };
        if shorter { return Err(format!("{}: what came from operation is shorter than what the Mac has — not written over", old.display())) }
    }
    std::fs::create_dir_all(old.parent().unwrap_or(Path::new("."))).map_err(io)?;
    let tmp = old.with_extension("tmp");
    std::fs::copy(new, &tmp).and_then(|_| std::fs::rename(&tmp, old)).map_err(io)
}
/// Files to take from the operating volume (relative to data/). Stock symbols are under equity in the config.
pub fn wanted(cfg: &Value) -> Res<Vec<String>> {
    let mut stocks: Vec<String> = vec![];
    for d in at_engines::registry::strategies().iter().map(|s| &s.decl).filter(|d| d.aux()) {
        let s = &cfg["equity"][d.id];
        let pair = serde_json::json!([s["equity_symbol"], s["bond_symbol"]]);
        stocks.extend(crate::names(if s["symbols"].is_null() { &pair } else { &s["symbols"] }, &format!("symbols of equity.{}", d.id))?);
    }
    let mut seen = std::collections::BTreeSet::new();
    stocks.retain(|s| seen.insert(s.clone()));
    Ok(LOGS.iter().map(|x| x.to_string()).chain(["maint_tiers.json".into()]).chain(stocks.iter().map(|s| format!("ohlcv/{s}_1d.parquet"))).collect())
}
fn pull(data: &Path, cfg: &Value) -> Res<()> {
    let l = wanted(cfg)?;
    let tmp = std::env::temp_dir().join(format!("at_ops_pull_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let r = l.iter().try_for_each(|f| {
        let to = tmp.join(f.replace('/', "_"));
        run(Command::new("docker").args(["cp", "-q", &format!("{}:/app/data/{f}", crate::stack::container("marketdata"))]).arg(&to))?;
        take(&to, &data.join(f))
    });
    std::fs::remove_dir_all(&tmp).ok();      // a temp folder
    r
}
/// An error when even one cannot be fetched — no settlement on stale data. Returns what the fetch found odd in the bars, each once: strategies share files.
pub fn refresh(root: &Path, data: &Path, cfg: &Value, coins: &[&str], start: &str) -> Res<std::collections::BTreeSet<String>> {
    let mut odd = std::collections::BTreeSet::new();
    eprintln!("[settlement] fetching stock daily bars and listing records from the operating volume");
    pull(data, cfg)?;
    for s in coins { eprintln!("[settlement] fetching the data of {s}"); odd.extend(fetch(root, data, s, start).map_err(|e| format!("fetching the data failed (to go on with what is there: --no-fetch): {e}"))?) }
    Ok(odd)
}

fn times(f: &Path) -> Res<Vec<i64>> { Ok(read_cols(f, &["open_time"])?.remove(0).i()?.into_iter().map(|t| t.div_euclid(1000)).collect()) }

/// How far all engines that watch stops on 1m bars can go together (microseconds) — the earliest last minute among the files of the configured symbols of enabled strategies, + 1 minute.
/// Listing-event 1-minute bars are checked per event when the replay spec is made (rust/at-engines/src/inputs.rs).
pub fn minute_end(data: &Path, cfg: &Value) -> Res<Option<i64>> {
    let mut end = None;
    let dirs = at_engines::registry::strategies().iter().filter_map(|s| match s.feed { Some(Feed::Spot { .. }) => Some((s.decl.id, "spot1m")), Some(Feed::Perp) => Some((s.decl.id, "lev1m")), _ => None });
    for (s, dir) in dirs {
        if cfg[s]["enabled"] != true { continue }
        for c in crate::names(&cfg[s]["coins"], &format!("{s}.coins"))? {
            let f = data.join(dir).join(format!("k1m_{c}USDT.parquet"));
            let last = times(&f)?.last().copied().ok_or_else(|| format!("{}: empty file", f.display()))? + MIN;
            end = Some(end.map_or(last, |e: i64| e.min(last)));
        }
    }
    Ok(end)
}

/// Every won rebalancing of kimp needs 1m bars of all transfer coins over a span; those that are missing: (coin, start s, end s).
/// Upbit has no bar for minutes without a trade, so rows cannot be counted → a span with rows in its first and last 30 minutes counts as fetched.
pub fn kimp_holes(data: &Path, trades: &[Value], coins: &[String]) -> Res<Vec<String>> {
    let mut out = vec![];
    for c in coins {
        let files = [format!("{c}_KRW_1m_upbit"), format!("{c}USDT_1m")].map(|n| data.join(format!("ohlcv_kimp_1m/{n}.parquet")));
        let have = files.iter().map(|f| if f.exists() { times(f) } else { Ok(vec![]) }).collect::<Res<Vec<_>>>()?;
        for t in trades.iter().filter(|t| t["engine"].as_str().is_some_and(|e| e.ends_with("rebalance"))) {
            let at = parse_iso(t["closed_at"].as_str().unwrap_or(""))?.div_euclid(MIN) * MIN;
            let (a, b, edge) = (at - 150 * MIN, at + 60 * MIN, 30 * MIN);
            let full = |h: &Vec<i64>| h.iter().any(|t| (a..a + edge).contains(t)) && h.iter().any(|t| (b - edge..b).contains(t));
            if !have.iter().all(full) { out.push(format!("{c}:{}:{}", a / 1_000_000, b / 1_000_000)) }
        }
    }
    Ok(out)
}
pub fn kimp_windows(root: &Path, data: &Path, holes: &[String], jobs: Option<&Path>) -> Res<()> {
    let bot = match jobs { Some(p) => p.to_path_buf(), None => super::run::build(root, "at-jobs")? };
    run(Command::new(bot).args(["replaydata", "kimp-windows", &holes.join(",")]).current_dir(root).env("AT_DATA_ROOT", data)).map(|_| ())
}

/// How many days ago the data ends — told when running without fetching.
pub fn age_days(end: i64, now: f64) -> f64 { now / 86_400.0 - end as f64 / DAY_US as f64 }

/// Strategies that read their signal bars from the copy of the quote store (data/market_snapshot).
pub fn stored(s: &str) -> bool { at_engines::registry::find(s).and_then(|x| x.feed).is_some_and(Feed::stored) }
/// How far the bars those strategies read reach together (microseconds). The copy grows once a day (00:15 UTC) — run over a day that has not come, it passes as 'no decision', and resuming never looks at that day again.
pub fn store_end(data: &Path, cfg: &Value, coins: &[&str]) -> Res<Option<i64>> {
    let mut ends = vec![];
    for s in coins.iter().filter(|s| stored(s)) {
        let v = at_engines::inputs::replay(cfg, data, s, 0.0, 0.0, 0.0)?;
        let specs = match v { Value::Array(l) => l, one => vec![one] };
        ends.extend(at_engines::build_replay(&specs, data)?.1.stores.iter().map(|(k, b)| (format!("{s}: {} {}", k.0, k.1), b.end())));
    }
    earliest(&ends)
}
/// The end of the bars that stop first (milliseconds → microseconds). Unknown when even one is empty.
pub fn earliest(ends: &[(String, Option<i64>)]) -> Res<Option<i64>> {
    let l = ends.iter().map(|(n, e)| e.map(|e| e * 1000).ok_or_else(|| format!("the store copy has no bars of {n}"))).collect::<Res<Vec<_>>>()?;
    Ok(l.into_iter().min())
}
