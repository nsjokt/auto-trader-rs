//! One weekly/monthly report in place of five old ones (weeklybrief, evaluation_weekly/monthly, paper_validation, paper_monthly). File = reports/evaluation/<period>_<Korean date>.md; the messenger gets a summary + that file.
//! The period is the week (Mon–Sun) or month that has just ended in UTC: it runs on Monday or the 1st at 09:00 Korean time = 00:00 UTC, so 'this week' is always empty.
//! Daily (D22) = the UTC day that has just ended, in place of the old bot's daily report — capital and peak are what the desk (at-runtime desk/account.rs) wrote to the ledger; market state and macro figures were left out.
//! Numbers come only from the ledger (data/trades.db) and the last settlement (reports/settlement) — no backtest is run here.
use crate::judge::{progress, Engine, TRADES_ONLY};
use at_runtime::replay::iso_naive;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub type Res<T> = Result<T, String>;
const BRIEF_MAX: usize = 1900;      // Discord's limit is 2,000 characters

/// brief = the messenger text, bad = why a section could not be made (if there is any, the job ends as failed).
pub struct Report { pub path: PathBuf, pub text: String, pub brief: String, pub bad: Vec<String> }

fn date(day: i64) -> String { iso_naive(day * 86_400_000_000)[..10].into() }
/// The latest four that have ended: (name, first day, day after the last).
fn spans(period: &str, now: f64) -> Res<Vec<(String, String, String)>> {
    let day = (now / 86400.0) as i64;
    let start = |k: i64| match period {
        "weekly" => date(day - (day + 3).rem_euclid(7) - 7 * k),
        _ => { let d = date(day); let m = d[..4].parse::<i64>().unwrap() * 12 + d[5..7].parse::<i64>().unwrap() - 1 - k; format!("{:04}-{:02}-01", m / 12, m % 12 + 1) }
    };
    let (last, unit) = match period { "weekly" => ("Last week", "weeks"), "monthly" => ("Last month", "months"), p => return Err(format!("unknown report period {p} (daily, weekly, monthly)")) };
    Ok((0..4).map(|k| (if k == 0 { last.into() } else { format!("{} {unit} ago", k + 1) }, start(k + 1), start(k))).collect())
}
fn before(d: &str) -> Res<String> { Ok(date(at_runtime::replay::parse_iso(&format!("{d}T00:00:00"))? / 86_400_000_000 - 1)) }
/// The files of a folder whose name ends with `end`.
pub(crate) fn files(dir: &Path, end: &str) -> Res<Vec<PathBuf>> {
    let mut v = std::fs::read_dir(dir).and_then(|l| l.map(|e| Ok(e?.path())).collect::<std::io::Result<Vec<_>>>()).map_err(|e| format!("{}: {e}", dir.display()))?;
    v.retain(|p| p.to_string_lossy().ends_with(end));
    Ok(v)
}

#[derive(Default)]
struct Perf { name: String, n: i64, pnl: f64, wins: i64, worst: f64, best: f64, turn: f64, usd_days: f64 }
/// Strategy trades only, by time of closing, largest profit first. usd_days = Σ amount × days held inside the period (tied).
fn perf(c: &Connection, from: &str, to: &str) -> Res<Vec<Perf>> {
    let e = |x: rusqlite::Error| format!("ledger read: {x}");
    let mut q = c.prepare(&format!("SELECT engine, COUNT(*), SUM(pnl_usd), SUM(pnl_usd > 0), MIN(pnl_usd), MAX(pnl_usd), SUM(size_usd)
        FROM trades WHERE closed_at >= ?1 AND closed_at < ?2 AND {TRADES_ONLY} GROUP BY engine ORDER BY 3 DESC")).map_err(e)?;
    let held = tied(c, from, to)?;
    let v = q.query_map(params![from, to], |r| Ok(Perf { name: r.get(0)?, n: r.get(1)?, pnl: r.get(2)?, wins: r.get(3)?, worst: r.get(4)?, best: r.get(5)?, turn: r.get(6)?, usd_days: held.get(&r.get::<_, String>(0)?).copied().unwrap_or(0.0) })).map_err(e)?.collect::<Result<_, _>>().map_err(e);
    v
}
/// Per strategy, money tied up inside the period × days — including trades closed later and those still open.
fn tied(c: &Connection, from: &str, to: &str) -> Res<BTreeMap<String, f64>> {
    let e = |x: rusqlite::Error| format!("ledger read: {x}");
    let mut q = c.prepare(&format!("SELECT engine, SUM(size_usd * (MIN(julianday(z), julianday(?2)) - MAX(julianday(opened_at), julianday(?1)))) FROM
        (SELECT engine, size_usd, opened_at, closed_at AS z FROM trades WHERE {TRADES_ONLY} UNION ALL SELECT engine, size_usd, opened_at, ?2 FROM open_positions) WHERE z > ?1 AND opened_at < ?2 GROUP BY engine")).map_err(e)?;
    let v = q.query_map(params![from, to], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?.collect::<Result<_, _>>().map_err(e);
    v
}
fn sum(v: &[Perf]) -> Perf { v.iter().fold(Perf::default(), |a, p| Perf { n: a.n + p.n, pnl: a.pnl + p.pnl, wins: a.wins + p.wins, ..a }) }
fn win(p: &Perf) -> String { if p.n == 0 { "—".into() } else { format!("{:.0}%", p.wins as f64 / p.n as f64 * 100.0) } }

/// One number of config.yaml. shortcut: reads only `key: number` indented by two spaces, use at_runtime::yaml when another form is needed.
pub(crate) fn setting(root: &Path, section: &str, key: &str) -> Res<f64> {
    let t = std::fs::read_to_string(root.join("config.yaml")).map_err(|e| format!("config.yaml: {e}"))?;
    t.lines().skip_while(|l| !l.starts_with(&format!("{section}:"))).skip(1).take_while(|l| l.is_empty() || l.starts_with([' ', '#']))
        .find_map(|l| l.strip_prefix(&format!("  {key}:"))?.split('#').next()?.trim().parse().ok()).ok_or_else(|| format!("config.yaml has no number {section}.{key}"))
}

/// The running coin engines (specs): those with their own ledger (state_dir), stocks (no seed) and ones switched off (window end = 0) are left out.
fn engines(root: &Path) -> Res<Vec<Engine>> {
    let dir = root.join("data/rust");
    let mut out = vec![];
    for p in files(&dir, ".spec.json")? {
        let v: Value = std::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string())).map_err(|e| format!("{}: {e}", p.display()))?;
        let s = |k: &str| v[k].as_str().map(String::from).ok_or_else(|| format!("{}: no {k}", p.display()));
        let name = s("name")?;
        if let (Some(seed), true, false) = (v["seed_usd"].as_f64().filter(|s| *s > 0.0), v["state_dir"].is_null(), v["window"][1].as_f64() == Some(0.0)) {
            out.push(Engine { name, seed, since: s("since")? });
        }
    }
    if out.is_empty() { Err(format!("{}: not one coin engine is running", dir.display())) } else { Ok(out) }
}

/// CSV that knows commas, line breaks and "" inside quotes.
pub(crate) fn csv(t: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell, mut quoted) = (vec![], vec![], String::new(), false);
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => { it.next(); cell.push('"') }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\n' if !quoted => { row.push(std::mem::take(&mut cell)); rows.push(std::mem::take(&mut row)) }
            '\r' if !quoted => {}
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() { row.push(cell); rows.push(row) }
    rows
}

fn usd(v: f64) -> String { format!("{}${:.2}", if v < 0.0 { "-" } else { "+" }, v.abs()) }
fn pct(v: &Value) -> String { v.as_f64().map_or("—".into(), |x| format!("{x:+.2}%")) }

/// The last settlement (the past run again with the engines used in operation) → (body, summary lines).
fn settlement(root: &Path, today: &str) -> Res<(String, Vec<String>)> {
    let dir = root.join("reports/settlement");
    let e = |p: &Path, x: String| format!("{}: {x}", p.display());
    let last = files(&dir, ".json")?.into_iter().max().ok_or("no settlement")?;
    let s: Value = serde_json::from_slice(&std::fs::read(&last).map_err(|x| e(&last, x.to_string()))?).map_err(|x| e(&last, x.to_string()))?;
    let day = s["date"].as_str().ok_or_else(|| e(&last, "no date".into()))?;
    if !s["total"].is_object() || s["engines"].as_array().is_none_or(Vec::is_empty) { return Err(e(&last, "no total or no results by engine".into())) }
    let trades = dir.join(day).join("trades_crypto.csv");
    let t = csv(&std::fs::read_to_string(&trades).map_err(|x| e(&trades, x.to_string()))?);
    let col = |k: &str| t.first().and_then(|h| h.iter().position(|c| c == k)).ok_or_else(|| e(&trades, format!("no column {k}")));
    let (ce, ca, cp) = (col("engine")?, col("closed_at")?, col("pnl_usd")?);
    let mut months: BTreeMap<&str, BTreeMap<&str, [Option<f64>; 12]>> = BTreeMap::new();
    for r in t.iter().skip(1) {
        let cell = |i: usize| r.get(i).map(String::as_str).unwrap_or("");
        let (at, pnl) = (cell(ca), cell(cp).parse::<f64>());
        let (Some(y), Some(m), Ok(pnl)) = (at.get(..4), at.get(5..7).and_then(|m| m.parse::<usize>().ok()).filter(|m| (1..=12).contains(m)), pnl) else { return Err(e(&trades, format!("unreadable row {r:?}").chars().take(200).collect())) };
        *months.entry(cell(ce)).or_default().entry(y).or_default()[m - 1].get_or_insert(0.0) += pnl;
    }
    let mut rows: Vec<(String, &Value, String)> = vec![("all".into(), &s["total"], pct(&s["total"]["mdd_pct"]))];
    rows.extend(s["equity"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v, pct(&v["mdd_pct"]))));
    for v in s["engines"].as_array().into_iter().flatten() { rows.push((v["engine"].as_str().unwrap_or("?").into(), v, v["max_dd_usd"].as_f64().map_or("—".into(), usd))) }
    let num = |v: &Value| v.as_f64().map_or("—".into(), |x| format!("{x}"));
    let mut b = format!("Settlement {day} (the past run again with the engines and config of operation) · this report is of {today}\n\n| Strategy | Per year | Total P&L | Start | Max drawdown | Trades | Win rate | Held over the same span |\n|---|---:|---:|---:|---:|---:|---:|---:|\n");
    let mut short = vec![];
    for (name, v, dd) in &rows {
        let seed = v["begin_usd"].as_f64().or(v["seed_usd"].as_f64()).map_or("—".into(), |x| format!("${x:.2}"));
        let hold = &v["bench"]["hold"];
        b += &format!("| {name} | {} | {} | {seed} | {dd} | {} | {} | {} {} |\n", pct(&v["cagr_pct"]), v["pnl_usd"].as_f64().map_or("—".into(), usd), num(&v["trades"]), v["win_pct"].as_f64().map_or("—".into(), |x| format!("{x}%")), hold["name"].as_str().unwrap_or(""), pct(&hold["cagr_pct"]));
        if v["cagr_pct"].is_number() { short.push(format!("• {name} {}", pct(&v["cagr_pct"]))) }
    }
    b += "\n### P&L by month ($)\n";
    for (eng, years) in &months {
        b += &format!("\n**{eng}**\n\n| Year | {} | Sum |\n|---|{}\n", (1..=12).map(|m| format!("{m}")).collect::<Vec<_>>().join(" | "), "---:|".repeat(13));
        for (y, m) in years { b += &format!("| {y} | {} | {:.1} |\n", m.iter().map(|v| v.map_or("-".into(), |x| format!("{x:.1}"))).collect::<Vec<_>>().join(" | "), m.iter().flatten().sum::<f64>()) }
    }
    short.insert(0, format!("**Settlement {day}** (per year)"));
    Ok((b, short))
}

pub(crate) fn ledger(root: &Path) -> Res<Connection> {
    let db = root.join("data/trades.db");
    Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY).and_then(|c| c.busy_timeout(Duration::from_secs(10)).map(|_| c)).map_err(|x| format!("{}: {x}", db.display()))
}
fn outside(c: &Connection, from: &str, to: &str) -> Res<String> {
    let (interest, moved): (f64, f64) = c.query_row("SELECT COALESCE(SUM(CASE WHEN trade_type = 'adjustment' THEN 0.0 ELSE pnl_usd END), 0.0), COALESCE(SUM(CASE WHEN trade_type = 'adjustment' THEN pnl_usd END), 0.0) FROM trades
        WHERE closed_at >= ? AND closed_at < ? AND trade_type IN ('floor', 'floor_anchor', 'adjustment')", params![from, to], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|x| format!("ledger read: {x}"))?;
    Ok(format!("Outside the strategies: interest {interest:+.2} USD · adjustments {moved:+.2} USD"))
}
/// Cuts at a line break to the length of a messenger text.
fn clip(lines: &[String]) -> String {
    let mut b = String::new();
    for l in lines {
        if b.chars().count() + l.chars().count() + 1 > BRIEF_MAX - 20 { b += "… the rest is in the attached file"; break }
        b += &format!("{l}\n");
    }
    b.trim_end().into()
}

/// One row of the asset record (that day 00:00 UTC): (capital, with open profit and loss — None when a price is unknown).
fn asset(c: &Connection, day: &str) -> Res<Option<(f64, Option<f64>)>> {
    c.query_row("SELECT capital, equity FROM equity_snapshots WHERE at = ? AND engine = 'TOTAL'", [format!("{day}T00:00:00+00:00")], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(|x| format!("reading the asset record: {x}"))
}
/// Is today's asset record still to be waited for? The desk writes it right after midnight. After 5 minutes the report goes out without it.
pub fn wait(root: &Path, now: f64) -> Res<bool> {
    let day = (now / 86400.0) as i64;
    Ok(now - (day * 86400) as f64 <= 300.0 && asset(&ledger(root)?, &date(day))?.is_none())
}

fn daily(root: &Path, now: f64) -> Res<Report> {
    let day = (now / 86400.0) as i64;
    let (from, to, c) = (date(day - 1), date(day), ledger(root)?);
    let err = |x: rusqlite::Error| format!("ledger read: {x}");
    let mut out = vec![format!("📊 **Daily report** {from} (one UTC day)")];
    let mut bad = vec![];
    match (asset(&c, &from)?, asset(&c, &to)?) {
        (a, Some((cap, eq))) => {
            out.push(match a {
                Some((was, _)) => format!("**Capital ${cap:.2}** · day {:+.2} USD ({:+.2}%)", cap - was, (cap - was) / was * 100.0),
                None => format!("**Capital ${cap:.2}** · P&L of the day unknown (no asset record of {from})"),
            });
            let peak = c.query_row("SELECT data FROM strategy_state WHERE slot = 'dd_guard'", [], |r| r.get::<_, String>(0)).optional().map_err(err)?.map(|d| serde_json::from_str::<Value>(&d).ok().and_then(|v| v["peak"].as_f64()).filter(|p| *p > 0.0));
            let known = if eq.is_some() { "" } else { " (on realised capital, a price of a holding is unknown)" };
            out.push(match peak {
                Some(Some(p)) => format!("Drawdown {:.2}%{known} · peak ${p:.2}", ((eq.unwrap_or(cap) - p) / p * 100.0).min(0.0)),
                Some(None) => { bad.push("the peak record (dd_guard) is broken".into()); "⚠️ Drawdown unknown (the peak record is broken — the drawdown limit looks at the same value)".into() }
                None => "Drawdown unknown (no peak record)".into(),
            });
        }
        (_, None) => { out.push("⚠️ No asset record — capital, P&L of the day and drawdown cannot be given (the account watch did not run at midnight)".into()); bad.push(format!("no asset record {to}")) }
    }
    let v = perf(&c, &from, &to)?;
    let s = sum(&v);
    out.push(format!("Trades {} · {:+.2} USD · win rate {}", s.n, s.pnl, win(&s)));
    for p in &v { out.push(format!("• {} {:+.2} USD, {} trades, win rate {}", p.name, p.pnl, p.n, win(p))) }
    out.push(outside(&c, &from, &to)?);
    let last: Vec<f64> = c.prepare(&format!("SELECT pnl_usd FROM trades WHERE closed_at < ? AND {TRADES_ONLY} ORDER BY closed_at DESC, id DESC LIMIT 100")).and_then(|mut q| q.query_map([&to], |r| r.get(0))?.collect()).map_err(err)?;
    let blocks: i64 = c.query_row("SELECT COUNT(*) FROM risk_blocks WHERE blocked_at >= ? AND blocked_at < ?", [&from, &to], |r| r.get(0)).map_err(err)?;
    out.push(format!("{} losses in a row · entry blocked {blocks} times", last.iter().take_while(|p| **p < 0.0).count()));
    let ev: Vec<(String, i64)> = c.prepare("SELECT event_type, COUNT(*) FROM events WHERE timestamp >= ? AND timestamp < ? GROUP BY 1 ORDER BY 1").and_then(|mut q| q.query_map([&from, &to], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()).map_err(err)?;
    if !ev.is_empty() { out.push(format!("Events: {}", ev.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(" · "))) }
    let sick: Vec<(String, String)> = c.prepare("SELECT timestamp, message FROM events WHERE timestamp >= ? AND timestamp < ? AND severity IN ('error', 'critical') ORDER BY id DESC LIMIT 3").and_then(|mut q| q.query_map([&from, &to], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()).map_err(err)?;
    for (at, m) in sick.iter().rev() { out.push(format!("⚠️ {} {}", at.get(..19).unwrap_or(at).replace('T', " "), m.chars().take(200).collect::<String>())) }
    Ok(Report { path: root.join(format!("reports/evaluation/daily_{from}.md")), text: format!("{}\n", out.join("\n")), brief: clip(&out), bad })
}

pub fn make(root: &Path, period: &str, now: f64) -> Res<Report> {
    if period == "daily" { return daily(root, now) }
    let (spans, today) = (spans(period, now)?, iso_naive(((now + 9.0 * 3600.0) * 1e6) as i64)[..10].to_string());
    let word = if period == "weekly" { "Weekly" } else { "Monthly" };
    let c = ledger(root)?;
    let err = |x: rusqlite::Error| format!("ledger read: {x}");
    let (mut md, mut brief, mut bad) = (format!("# {word} report — {today}\n"), vec![format!("📋 **{word} report** ({today})")], vec![]);

    // P&L — interest and adjustments are no trades
    md += "\n## Paper trading P&L (coin strategies, without interest and adjustments)\n";
    for (k, (name, from, to)) in spans.iter().enumerate() {
        let s = sum(&perf(&c, from, to)?);
        let line = format!("{name} ({from}~{}): {:+.2} USD ({} trades, win rate {})", before(to)?, s.pnl, s.n, win(&s));
        md += &format!("- {line}\n");
        if k == 0 { brief.push(format!("**{line}**")) }
    }
    let (from, to) = (&spans[0].1, &spans[0].2);
    let extra = outside(&c, from, to)?;
    md += &format!("- {} {extra}\n", spans[0].0);
    brief.push(extra);

    // By strategy — the period that has just ended, and for a weekly report 30 days too (a week has only a few trades)
    let capital = setting(root, "account", "initial_capital_usd")?;
    let mine = perf(&c, from, to)?;
    let mut tables = vec![(spans[0].0.clone(), from.clone())];
    if period == "weekly" { tables.push(("Last 30 days".into(), date(at_runtime::replay::parse_iso(&format!("{to}T00:00:00"))? / 86_400_000_000 - 30))) }
    for (name, from) in tables {
        let days = |d: &str| at_runtime::replay::parse_iso(&format!("{d}T00:00:00")).map(|u| u as f64 / 86_400e6);
        let (v, n) = (perf(&c, &from, to)?, days(to)? - days(&from)?);
        let s = sum(&v);
        let head = format!("{name}, total {:+.2} USD · {:+.1}% a year on the account · invested {:.1}% on average", s.pnl, s.pnl / capital / n * 365.0 * 100.0, tied(&c, &from, to)?.values().sum::<f64>() / n / capital * 100.0);
        md += &format!("\n## {name} by strategy\n{head}\n");
        if v.is_empty() { md += "- no closed trades\n"; continue }
        md += "\n| Strategy | Trades | P&L | Win rate | Worst | Best | Invested | Of the traded amount |\n|---|---:|---:|---:|---:|---:|---:|---:|\n";
        for p in &v { md += &format!("| {} | {} | {:+.2} | {} | {:+.2} | {:+.2} | {:.2}% | {} |\n", p.name, p.n, p.pnl, win(p), p.worst, p.best, p.usd_days / n / capital * 100.0, if p.turn > 0.0 { format!("{:+.2}%", p.pnl / p.turn * 100.0) } else { "—".into() }) }
        if name == "Last 30 days" { brief.push(head) }
    }
    for p in &mine {
        let mark = if p.n < 5 { "🟡 few trades" } else if p.pnl < 0.0 { "🔴 loss" } else if (p.wins as f64) < p.n as f64 * 0.4 { "🟡 low win rate" } else { "✅" };
        brief.push(format!("• {} {:+.2} USD, {} trades, win rate {} {mark}", p.name, p.pnl, p.n, win(p)));
    }

    // Holdings and quiet strategies
    let open: Vec<(String, String, f64, String)> = c.prepare("SELECT engine, symbol, size_usd, opened_at FROM open_positions ORDER BY engine, opened_at").and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect()).map_err(err)?;
    md += &format!("\n## Coin strategies hold now: {}\n", open.len());
    for (e, s, usd, at) in &open { md += &format!("- {e} {s} ${usd:.2} · since {}\n", at.get(..16).unwrap_or(at).replace('T', " ")) }
    let active: Vec<String> = c.prepare("SELECT engine_name FROM engine_control WHERE effective_active = 1 ORDER BY engine_name").and_then(|mut q| q.query_map([], |r| r.get(0))?.collect()).map_err(err)?;
    let quiet: Vec<(&String, bool)> = active.iter().filter(|a| !mine.iter().any(|p| p.name == **a)).map(|a| (a, open.iter().any(|o| o.0 == *a))).collect();
    md += &format!("\n## Strategies switched on that closed nothing: {}\n", quiet.len());
    for (e, holds) in &quiet { md += &format!("- {e}: {}\n", if *holds { "holding" } else { "holds nothing either" }) }
    brief.push(format!("Coin strategies hold {} · closed nothing: {} strategies ({} hold nothing either)", open.len(), quiet.len(), quiet.iter().filter(|q| !q.1).count()));

    // verdicts — a failure does not silently drop the section
    md += "\n## Progress of the verdicts by strategy (since the wallets were separated · 20 trades, 10 for event strategies, or 6 months)\n";
    match engines(root).and_then(|e| progress(&c, &e, now, &root.join("results/parity"))) {
        Ok(rows) => {
            if rows.is_empty() { md += "- no closed trades since the wallets were separated\n" }
            for r in &rows { md += &format!("{}\n", r.line()) }
            brief.push(format!("**Verdicts** in progress: {}", rows.iter().filter(|r| r.going()).count()));
            brief.extend(rows.iter().filter(|r| r.is_forward() || !r.going()).map(|r| r.line().replacen("- ", "• ", 1)));
        }
        Err(e) => { md += &format!("- ⚠️ computing the verdicts failed: {e}\n"); brief.push(format!("⚠️ computing the verdicts failed: {e}")); bad.push(format!("verdicts: {e}")) }
    }
    md += "\n## Settlement\n";
    match settlement(root, &today) {
        Ok((b, short)) => { md += &b; brief.extend(short) }
        Err(e) => { md += &format!("- ⚠️ could not read the settlement: {e}\n"); brief.push(format!("⚠️ could not read the settlement: {e}")); bad.push(format!("settlement: {e}")) }
    }

    Ok(Report { path: root.join(format!("reports/evaluation/{period}_{today}.md")), text: md, brief: clip(&brief), bad })
}
