//! Discord commands — reads the channel every 2 s (REST) and answers `!command` through the API of the screen server. Brought over from the old Python messenger (Telegram and Slack were left out, there are no keys).
//! No command runs twice: a message id is written to the file **before** its command runs (a death in between loses it once). Commands that were there before the start are not run, and it says so.
//! Commands that change something run one at a time in order, and not at all when the message is over 5 minutes old. Only the two slow ones (ask, report) run apart, so they do not hold up a halt.
use crate::alerts::{q, redact};
use crate::web::num;
use crate::{brief, replace, Res};
use at_runtime::live::{catch_signals, STOP};
use at_runtime::replay::iso_naive;
use at_runtime::{data::read_candles, ledger::now_s};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const API: &str = "https://discord.com/api/v10";
const LIMIT: usize = 2000;      // The limit of one message (characters)
const EVERY: f64 = 2.0;
const LATE_S: f64 = 300.0;
const EPOCH_MS: u64 = 1_420_070_400_000;      // where Discord's message ids start (2015-01-01)
/// Commands that change something — not run when late.
const CONTROL: [&str; 5] = ["!pause", "!resume", "!halt", "!reduce", "!unhalt"];
const SLOW: [&str; 2] = ["!ask", "!report"];

const COMMANDS: [(&str, &str); 21] = [
    ("!help", "this list of commands"),
    ("!status", "bot state + active positions"),
    ("!health", "health (capital/regime/uptime)"),
    ("!engines", "engine states (ACTIVE/BLOCKED/PAUSED)"),
    ("!positions", "what is held now (coin ledger + stock paper wallets — manual paper orders are on the web page)"),
    ("!pause <engine_name>", "pause an engine (e.g. !pause {engine})"),      // {engine} = example_engine()
    ("!resume <engine_name>", "resume an engine"),
    ("!screenshot <tab>", "not available now (needs a browser — look at the web page)"),
    ("!sim <strategy> <coin>", "backtest result of that strategy and coin (last settlement)"),
    ("!report", "send the daily report to Discord now"),
    ("!trades [N]", "last N trades (default 10)"),
    ("!events [N]", "last N critical events (default 10)"),
    ("!risk", "blocks of the 5 risk layers (24h/5m) + capital/drawdown"),
    ("!regime", "present regime + its changes + active/blocked engines"),
    ("!sim_results [N]", "N validated combinations (by Calmar, default 10)"),
    ("!reconcile", "paper balances against risk_capital (is the P&L right)"),
    ("!macro", "FRED macro signals (DXY/VIX/10Y/M2/Fed) — shows macro_score"),
    ("!halt [reason]", "🚨 emergency stop — blocks every new entry of the coin strategies (the two stock strategies do not read this switch)"),
    ("!reduce [reason]", "⚠️ REDUCING — new entries blocked (only closes allowed)"),
    ("!unhalt [reason]", "✅ ACTIVE — back to normal trading"),
    ("!ask [coin] [interval]", "TradingAgents Bull/Bear analysis (LLM, default ETH 2h)"),
];

// ── requests to the outside ──
/// One answer. code 0 = none received (why is in body). left and reset = tries left at this address and seconds until they are refilled.
#[derive(Default, Debug, Clone)]
pub struct Got { pub code: u16, pub wait: Option<f64>, pub left: Option<f64>, pub reset: Option<f64>, pub body: String }

/// Headers holding a key go in on stdin, not as arguments (so the process list does not show them).
pub fn curl(secs: u32, cfg: &str) -> Got {
    let run = || {
        let mut c = Command::new("curl").args(["-q", "-sS", "--compressed", "-m", &secs.to_string(), "--max-filesize", "33554432", "-A", "generic-client", "-K", "-", "-w", "\n%{http_code}|%header{retry-after}|%header{x-ratelimit-remaining}|%header{x-ratelimit-reset-after}"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        c.stdin.take().unwrap().write_all(cfg.as_bytes())?;
        c.wait_with_output()
    };
    let o = match run() { Ok(o) => o, Err(e) => return Got { body: format!("curl: {e}"), ..Default::default() } };
    if !o.status.success() { return Got { body: String::from_utf8_lossy(&o.stderr).trim().into(), ..Default::default() } }
    let out = String::from_utf8_lossy(&o.stdout);
    let (body, tail) = out.rsplit_once('\n').unwrap_or(("", ""));
    let mut t = tail.split('|');
    let code = t.next().and_then(|c| c.parse().ok()).unwrap_or(0);
    let mut sec = || t.next().and_then(|x| x.parse::<f64>().ok()).filter(|x| x.is_finite() && *x >= 0.0);
    Got { code, wait: sec(), left: sec(), reset: sec(), body: body.into() }
}
fn enc(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }

/// The screen server's answer → JSON. Failure = {"error": …}.
pub fn answer(g: &Got) -> Value {
    let v = serde_json::from_str::<Value>(&g.body);
    if g.code == 0 { return json!({"error": if g.body.is_empty() { "no answer" } else { &g.body }}) }
    if g.code < 400 { return v.unwrap_or_else(|e| json!({"error": format!("the answer is not JSON: {e}")})) }
    let v = v.unwrap_or(Value::Null);      // an error answer may not be JSON
    if !none(&v["error"]) { return v }
    json!({"error": format!("HTTP {} {}", g.code, text(&v["detail"], "")).trim_end()})
}
/// (method, path, query) → answer.
pub type Api<'a> = &'a dyn Fn(&str, &str, &[(&str, &str)]) -> Value;

/// The curl config for the screen server. The control token goes only with requests that change something.
pub fn request(base: &str, token: &str, method: &str, path: &str, args: &[(&str, &str)]) -> String {
    let query = args.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect::<Vec<_>>().join("&");
    let mut c = format!("url = {}\n", q(&format!("{base}{path}{}{query}", if query.is_empty() { "" } else { "?" })));
    if method != "GET" {
        c += &format!("request = {}\ndata = \"\"\n", q(method));
        if !token.is_empty() { c += &format!("header = {}\n", q(&format!("Authorization: Bearer {token}"))) }
    }
    c
}

// ── commands ──
/// What one command uses. say = send one answer (progress too).
pub struct Env<'a> { pub root: &'a Path, pub base: &'a str, pub user: &'a str, pub now: f64, pub api: Api<'a>, pub llm: Option<brief::Ask<'a>>, pub say: &'a dyn Fn(&str) }

fn none(v: &Value) -> bool { match v { Value::Null => true, Value::Bool(b) => !b, Value::Number(n) => n.as_f64() == Some(0.0), Value::String(s) => s.is_empty(), Value::Array(a) => a.is_empty(), Value::Object(o) => o.is_empty() } }
/// Text as it is, a number as written, empty = `or`.
fn text(v: &Value, or: &str) -> String { match v { Value::Null => or.into(), Value::String(s) if s.is_empty() => or.into(), Value::String(s) => s.clone(), v => v.to_string() } }
fn list(v: &Value) -> &[Value] { v.as_array().map_or(&[], Vec::as_slice) }
/// A missing number is ?, not 0.
fn amt(v: &Value, show: impl Fn(f64) -> String) -> String { num(v).map_or("?".into(), show) }
fn cut(s: &str, n: usize) -> String { s.chars().take(n).collect() }
fn stamp(v: &Value) -> String { cut(&text(v, ""), 19).replace('T', " ") }
/// 1234567.891 → 1,234,567.89
fn comma(x: f64, d: usize) -> String {
    let s = format!("{:.d$}", x.abs());
    let (i, tail) = s.split_at(s.find('.').unwrap_or(s.len()));
    let body: String = i.char_indices().map(|(k, c)| if k > 0 && (i.len() - k) % 3 == 0 { format!(",{c}") } else { c.into() }).collect();
    format!("{}{body}{tail}", if x.is_sign_negative() { "-" } else { "" })
}
fn count(args: &[&str]) -> usize { args.first().filter(|a| a.bytes().all(|b| b.is_ascii_digit())).and_then(|a| a.parse().ok()).unwrap_or(10) }
impl Env<'_> {
    fn get(&self, path: &str) -> Value { (self.api)("GET", path, &[]) }
    /// An empty value with a failure mark is an error — answering a failure with 'none' would deny positions that exist.
    fn read(&self, path: &str, key: &str, err: &str, args: &[(&str, &str)]) -> Res<Value> {
        let r = (self.api)("GET", path, args);
        for e in ["error", err] { if none(&r[key]) && !none(&r[e]) { return Err(text(&r[e], "?")) } }
        if r.get(key).is_none() { return Err(format!("the web server's answer has no {key}")) }
        Ok(r)
    }
    fn clock(&self, n: usize) -> String { iso_naive((self.now * 1e6) as i64)[11..11 + n].into() }
}

fn usd(h: &Value) -> String { h["capital"].as_f64().map_or_else(|| format!("could not be read — {}", text(&h["trades_error"], "?")), |c| format!("${c:.2}")) }
fn today(h: &Value) -> String {
    if !none(&h["trades_error"]) { return format!("could not be read — {}", text(&h["trades_error"], "?")) }
    format!("{} trades (PnL ${})", text(&h["trades_today"]["count"], "?"), amt(&h["trades_today"]["pnl_usd"], |x| format!("{x:+.2}")))
}
fn holdings(h: &Value) -> Vec<String> {
    let mut l: Vec<String> = list(&h["positions"]).iter().map(|p| format!("  • **{}** ${}{}{} — {}", text(&p["symbol"], "?"), amt(&p["usd"], |x| comma(x, 2)),
        match p["side"].as_str() { None | Some("") => String::new(), Some("long") => " long".into(), Some("short") => " short".into(), Some(s) => format!(" {s}") },
        p["pnl"].as_f64().map_or(String::new(), |x| format!(" (unrealised P&L ${}{})", if x.is_sign_negative() { "" } else { "+" }, comma(x, 2))), text(&p["engine"], "?"))).collect();
    if !none(&h["positions_error"]) { l.push(format!("  ⚠️ something could not be read, there may be more — {}", text(&h["positions_error"], ""))) }
    if !none(&h["positions_note"]) { l.push(format!("  {}", text(&h["positions_note"], ""))) }
    l
}

/// Help examples come from the registration table, so the help names only registered strategies: the first engine with a settlement name, the first strategy replayed from stored bars.
fn example_engine() -> &'static str { at_engines::registry::strategies().iter().find_map(|s| s.labels.first()).map_or("<engine_name>", |l| l.0) }
fn example_strategy() -> &'static str { at_engines::registry::strategies().iter().find(|s| s.feed.is_some_and(|f| f.stored())).map_or("<strategy>", |s| s.decl.id) }
fn help(e: &Env) -> String {
    format!("**🤖 Auto Trader Bot commands**\n\n{}\n\nDashboard: {}", COMMANDS.iter().map(|(c, d)| format!("`{c}` — {}", d.replace("{engine}", example_engine()))).collect::<Vec<_>>().join("\n"), e.base)
}
fn status(e: &Env) -> String {
    let h = e.get("/api/health/full");
    if !h["error"].is_null() { return format!("❌ Dashboard API error: {}", text(&h["error"], "?")) }
    let (p, n) = (&h["processes"], list(&h["positions"]).len());
    let mut l = vec![format!("**🤖 Auto Trader status** — {}", e.clock(8)), String::new(), "**Processes**:".into(),
        [("bot", "Bot"), ("supervisor", "Supervisor"), ("dashboard", "Dashboard")].iter().filter(|(k, _)| p[k].is_object()).map(|(k, t)| format!("  {t}: {}", if none(&p[k]["alive"]) { "🔴" } else { "🟢" })).collect::<Vec<_>>().join(" ")];
    if !none(&h["bot"]["pid"]) { l.push(format!("  PID {} · uptime {} · RSS {}MB", h["bot"]["pid"], text(&h["bot"]["uptime"], "?"), text(&h["bot"]["rss_mb"], "?"))) }
    l.extend([String::new(), format!("**Capital**: {} | **Regime**: {}", usd(&h), text(&h["regime"], "—")), format!("**Trades in 24 hours**: {}", today(&h)),
        if !h["positions"].is_array() && none(&h["positions_error"]) { "**Active positions**: could not be read — the web server's answer has no positions".into() } else if n > 0 || none(&h["positions_error"]) { format!("**Active positions**: {n}") } else { format!("**Active positions**: could not be read — {}", text(&h["positions_error"], "")) }]);
    if n > 0 { l.push(String::new()); l.extend(holdings(&h)) }
    l.join("\n")
}
fn health(e: &Env) -> String {
    let h = e.get("/api/health/full");
    if !h["error"].is_null() { return format!("❌ {}", text(&h["error"], "?")) }
    let errs = list(&h["errors_24h"]);
    let mut l = vec![format!("**💚 Health** — {}", e.clock(5)), format!("Capital: {}", usd(&h)), format!("Regime: {}", text(&h["regime"], "—")), format!("Trades in 24 hours: {}", today(&h)),
        if !errs.is_empty() || none(&h["errors_error"]) { format!("24h ERROR: {}", text(&h["errors_24h_count"], &errs.len().to_string())) } else { format!("24h ERROR: could not be read — {}", text(&h["errors_error"], "")) }];
    if !errs.is_empty() {
        l.extend([String::new(), "**Latest ERROR lines (last 3)**:".into()]);
        l.extend(errs[errs.len().saturating_sub(3)..].iter().map(|x| format!("```{}```", cut(&text(x, ""), 200))));
    }
    l.join("\n")
}
fn engines(e: &Env) -> Res<String> {
    let r = e.read("/api/engines", "engines", "error", &[])?;
    let l = list(&r["engines"]);
    if l.is_empty() { return Ok("no engine information".into()) }
    let row = |x: &Value| {
        let state = if none(&x["active"]) { "🔴 PAUSED" } else if !x["effective_active"].is_null() && none(&x["effective_active"]) { "🟡 BLOCKED BY REGIME" } else { "🟢 ACTIVE" };
        format!("{:40}  {state:25}  {:4}", cut(&text(&x["engine_name"], "?"), 40), text(&x["circuit_breaker_count"], "?"))
    };
    Ok(format!("```\n{:40}  {:25}  {:4}\n{}\n{}\n```", "Engine", "State", "CB", "-".repeat(75), l.iter().map(row).collect::<Vec<_>>().join("\n")))
}
fn positions(e: &Env) -> Res<String> {
    let h = e.read("/api/health/full", "positions", "positions_error", &[])?;
    let n = list(&h["positions"]).len();
    Ok(if n == 0 { "no active positions".into() } else { format!("**{n} active positions**\n{}", holdings(&h).join("\n")) })
}
fn pause(e: &Env, args: &[&str], act: &str) -> String {
    let Some(name) = args.first() else { return format!("usage: `!{act} <engine_name>`") };
    let r = (e.api)("POST", &format!("/api/engines/{}/{act}", enc(name)), if act == "pause" { &[("reason", "discord")] } else { &[] });
    if r["ok"] == true { return format!("✅ `{name}` {act}d{}", if act == "pause" { " (the bot follows within ~10 s)" } else { "" }) }
    format!("❌ {}", text(&r["error"], &text(&r["note"], "?")))
}
fn sim(e: &Env, args: &[&str]) -> String {
    if args.len() < 2 { return format!("usage: `!sim <strategy> <coin>`\ne.g. `!sim {} ETH`", example_strategy()) }
    let coin = args[if args.len() > 3 { 2 } else { 1 }].to_uppercase();      // the old form (strategy exchange symbol interval) is taken too
    let d = (e.api)("GET", "/api/backtest_replay", &[("strategy", args[0]), ("coin", &coin)]);
    if !none(&d["error"]) { return format!("❌ {}", text(&d["error"], "?")) }
    let n = |k: &str, unit: &str| num(&d["stats"][k]).map_or("—".into(), |x| format!("{x:.2}{unit}"));
    format!("✅ **{}** {coin} backtest — settlement {} (same engine as in operation)\nTrades: {} ({} years) · win rate {}\nAnnual return: {} · max drawdown {} · Calmar {}\nStart ${} → ${}{}", text(&d["engine"], "?"), text(&d["source"], "?"), text(&d["stats"]["n"], "?"),
        if none(&d["years"]) { "—".into() } else { d["years"].to_string() }, n("wr", "%"), n("cagr", "%"), n("mdd", "%"), n("calmar", ""), amt(&d["initial"], |x| comma(x, 0)), amt(&d["final_capital"], |x| comma(x, 0)),
        if d["seed_coins"].as_i64().unwrap_or(1) > 1 { format!(" (the seed is shared by {} symbols — only the P&L of {coin} is added)", d["seed_coins"]) } else { String::new() })
}
fn report(e: &Env) -> String {
    (e.say)("📊 Sending the daily report...");
    let r = (e.api)("POST", "/api/report/run_now", &[]);
    if r["ok"] == true { format!("✅ report of {} sent\nCapital: ${}, Trades today: {}", text(&r["report_date"], "?"), text(&r["capital"], "?"), text(&r["trades_today"], "?")) } else { format!("❌ {}", text(&r["error"], "?")) }
}
fn events(e: &Env, args: &[&str]) -> Res<String> {
    let j = e.read("/api/events", "events", "error", &[("limit", &count(args).to_string())])?;
    let l = list(&j["events"]);
    if l.is_empty() { return Ok("no events".into()) }
    let row = |r: &Value| format!("{}  {}  {:20}  {:25}  {}", stamp(&r["timestamp"]), match r["severity"].as_str().unwrap_or("info") { "info" => "ℹ️", "warning" => "⚠️", "error" => "❌", "critical" => "🚨", _ => "•" },
        text(&r["event_type"], "?"), cut(&text(&r["engine"], "-"), 25), cut(&text(&r["message"], ""), 80));
    Ok(format!("**Latest events ({})**\n```\n{}\n```", l.len(), l.iter().map(row).collect::<Vec<_>>().join("\n")))
}
fn trades(e: &Env, args: &[&str]) -> Res<String> {
    let j = e.read("/api/instances/full", "recent_trades", "trades_error", &[])?;
    let l: Vec<&Value> = list(&j["recent_trades"]).iter().take(count(args)).collect();
    if l.is_empty() { return Ok("no recent trades".into()) }
    let row = |t: &&Value| format!("{}  {:20}  {:10}  ${}", stamp(&t["closed_at"]), text(&t["engine"], "?"), text(&t["symbol"], "?"), amt(&t["pnl_usd"], |p| format!("{}{p:.2}", if p >= 0.0 { "+" } else { "" })));
    Ok(format!("**Latest trades ({})**\n```\n{}\n```", l.len(), l.iter().map(row).collect::<Vec<_>>().join("\n")))
}
fn risk(e: &Env) -> String {
    let r = e.get("/api/risk");
    if !r["error"].is_null() && none(&r["by_layer_24h"]) { return format!("❌ {}", text(&r["error"], "?")) }
    let money = |k: &str| num(&r[k]).filter(|x| *x != 0.0).map_or("—".into(), |x| format!("${x:.2}"));
    let mut l = vec![format!("**⚠️ Risk exposure** — {}", e.clock(5)), format!("Capital: {}", money("capital")), format!("Initial: {}", money("initial_capital")), format!("Since the start: {}", num(&r["drawdown_pct"]).map_or("—".into(), |d| format!("{d:+.2}%"))),
        String::new(), format!("**Risk Blocks (24h total {}, last 5m {})**", text(&r["total_blocks_24h"], "?"), text(&r["total_blocks_5m"], "?")), "```".into()];
    let (day, now) = (&r["by_layer_24h"], &r["by_layer_5m"]);
    let mut layers: Vec<&String> = [day, now].iter().filter_map(|m| m.as_object()).flat_map(|m| m.keys()).collect();
    layers.sort();
    layers.dedup();
    for k in layers {
        let name = match k.as_str() { "layer_1" => "Layer 1 (position size)", "layer_2" => "Layer 2 (concurrent positions)", "layer_3" => "Layer 3 (time loss)", "layer_4" => "Layer 4 (regime)", "layer_5" => "Layer 5 (capital)", k => k };
        l.push(format!("{name:30}  24h={:>6}  5m={:>4}", text(&day[k], "0"), text(&now[k], "0")));      // a layer that never blocked is not in the answer = 0
    }
    l.push("```".into());
    let top = list(&r["top_engines_24h"]);
    if !top.is_empty() { l.push("**Top engines 24h**:".into()) }
    l.extend(top.iter().take(5).map(|t| format!("  • {:40} {}", text(&t["engine"], "?"), t["count"])));
    l.join("\n")
}
fn icon(regime: &str) -> &'static str { match regime { "bull" => "🟢", "neutral" => "🟡", "bear" => "🔴", _ => "⚪" } }
fn regime(e: &Env) -> Res<String> {
    let r = e.read("/api/regime", "current", "engines_error", &[])?;
    let cur = text(&r["current"], "—");
    let mut l = vec![format!("**🌐 Regime** — {}", e.clock(5)), format!("Now: {} **{}**", icon(&cur), cur.to_uppercase()), String::new()];
    for (k, t) in [("active_in_regime", "🟢 ACTIVE"), ("blocked_in_regime", "🟡 BLOCKED BY REGIME")] {
        let v = list(&r[k]);
        if !v.is_empty() { l.push(format!("{t} ({}):", v.len())) }
        l.extend(v.iter().map(|n| format!("  • {}", text(n, "?"))));
    }
    let h = list(&r["history"]);
    if !h.is_empty() {
        l.extend([String::new(), format!("**Latest regime changes ({})**", h.len()), "```".into()]);
        l.extend(h.iter().take(5).map(|x| format!("{}  {}", stamp(&x["timestamp"]), cut(&text(&x["message"], ""), 60))));
        l.push("```".into());
    } else if none(&r["history_error"]) { l.push("\n*(no regime change recorded — none since the bot started)*".into()) }
    else { l.push(format!("\n*(could not read the changes — {})*", text(&r["history_error"], ""))) }
    Ok(l.join("\n"))
}
fn macros(e: &Env) -> Res<String> {
    let r = e.read("/api/regime", "macro", "macro_error", &[])?;
    let m = &r["macro"];
    if m["enabled"] == false && m["score"].is_null() { return Ok("📊 FRED macro is off — add `FRED_API_KEY=<key>` to `.env`, then restart the dashboard".into()) }
    if !none(&m["error"]) { return Ok(format!("❌ could not read FRED — {}", text(&m["error"], ""))) }      // the score 0 of such a moment is no measured value
    let reg = text(&m["regime"], "—");
    let names = [("DTWEXBGS", "USD Index "), ("VIXCLS", "VIX       "), ("DGS10", "10Y Treas "), ("M2SL", "M2 Money  "), ("WALCL", "Fed Assets")];
    let rows: Vec<String> = names.iter().filter(|(k, _)| m["signals"][k].is_object()).map(|(k, n)| {
        let s = &m["signals"][k];
        format!("{n} {:>14}  ({})", amt(&s["value"], |x| format!("{x:.2}")), num(&s["change_30d_pct"]).map_or("    —  ".into(), |c| format!("{:+6.2}%", c * 100.0)))
    }).collect();
    Ok(format!("**📊 FRED Macro** — {}\n\n**Macro Score**: {}\n\n**Signals (30d change)**:\n```\n{}\n```\n\n_macro_score: + → bull bias, - → bear bias (normalised -1~+1)_", e.clock(5),
        num(&m["score"]).map_or("—".into(), |s| format!("{s:+.4} {} ({})", icon(&reg), reg.to_uppercase())), rows.join("\n")))
}
fn reconcile(e: &Env) -> String {
    let r = e.get("/api/reconciliation");
    if !r["error"].is_null() && none(&r["paper_balances"]) { return format!("❌ {}", text(&r["error"], "?")) }
    let two = |v: &Value| amt(v, |x| format!("{x:.2}"));
    let lost = |k: &str| (!none(&r[k])).then(|| format!("could not be read — {}", text(&r[k], "")));
    let mut l = vec![format!("**🔍 Reconciliation** — {}", e.clock(5)), String::new(), "**Risk Capital** (sum of trades.db):".into()];
    match lost("trades_error") {
        Some(x) => l.push(format!("  {x}")),
        None => l.extend([format!("  Initial: ${}", two(&r["initial_capital"])), format!("  Closed PnL: ${} ({} trades)", amt(&r["closed_pnl_total"], |x| format!("{x:+.4}")), text(&r["n_closed_trades"], "?")), format!("  → Current: ${}", two(&r["risk_capital"]))]),
    }
    l.extend([String::new(), "**Paper State** (paper_state.db):".into()]);
    l.extend(lost("paper_error").map(|x| format!("  {x}")));
    for (k, i) in r["paper_balances"].as_object().into_iter().flatten() {
        if !none(&i["parse_error"]) { l.push(format!("  [{k}] parse error")); continue }
        l.push(format!("  **{k}**: {}", i["balances"].as_object().into_iter().flatten().map(|(c, v)| format!("{c}={}", two(v))).collect::<Vec<_>>().join(", ")));
        if !none(&i["n_short_positions"]) { l.push(format!("    + {} positions (margin ${})", i["n_short_positions"], two(&i["short_positions_margin_used"]))) }
    }
    let open = list(&r["active_positions_db"]);
    l.extend([String::new(), format!("**Active positions (DB)**: {}", lost("trades_error").unwrap_or_else(|| format!("{}", open.len())))]);
    l.extend(open.iter().take(5).map(|p| format!("  • {} {} ${}", cut(&text(&p["engine"], "?"), 30), cut(&text(&p["symbol"], "?"), 8), amt(&p["size_usd"], |x| format!("{x:.0}")))));
    l.extend([String::new(), format!("_{}_", text(&r["note"], ""))]);
    l.join("\n")
}
fn sim_results(e: &Env, args: &[&str]) -> Res<String> {
    let r = e.read("/api/validated_combos", "combos", "error", &[])?;
    let mut l: Vec<&Value> = list(&r["combos"]).iter().collect();
    if l.is_empty() { return Ok("no validated combinations".into()) }
    l.sort_by(|a, b| num(&b["calmar"]).unwrap_or(-999.0).total_cmp(&num(&a["calmar"]).unwrap_or(-999.0)));
    l.truncate(count(args));
    let n = |c: &Value, k: &str, by: f64, d: usize| num(&c[k]).map_or("—".into(), |x| format!("{:.d$}", x * by));
    let row = |c: &&Value| { let s = |k: &str, n: usize| cut(&text(&c[k], "?"), n); format!("{:12} {:12} {:6} {:5} {:>7} {:>7} {:>6}  {}", s("strategy", 12), s("exchange", 12), s("coin", 6), s("interval", 5), n(c, "calmar", 1.0, 2), n(c, "mdd_pct", 1.0, 2), n(c, "win_rate", 100.0, 1), s("source", 20)) };
    Ok(format!("**🧪 Validated combinations Top {}** (by Calmar)\n```\n{:12} {:12} {:6} {:5} {:>7} {:>7} {:>6}  Source\n{}\n{}\n```", l.len(), "Strategy", "Exch", "Coin", "Int", "Calmar", "MDD%", "Win%", "-".repeat(90), l.iter().map(row).collect::<Vec<_>>().join("\n")))
}
fn state(e: &Env, args: &[&str], to: &str, mark: &str) -> String {
    let why = if args.is_empty() { "discord".into() } else { args.join(" ") };
    let r = (e.api)("POST", "/api/risk/state", &[("state", to), ("reason", &why), ("updated_by", &format!("discord:{}", e.user))]);
    if r["ok"] == true { format!("{mark} **{to}** is set\nreason: {why}\n_The bot follows within ~10 seconds._") } else { format!("❌ {}", text(&r["error"], "?")) }
}

/// One opinion {action, confidence, reasoning, key_factors}. Unreadable counts as skip and 0, with the reason.
fn opinion(t: &str) -> Value {
    let v = t.find('{').zip(t.rfind('}')).filter(|(a, b)| a < b).and_then(|(a, b)| serde_json::from_str::<Value>(&t[a..=b]).ok()).filter(Value::is_object);
    let v = v.unwrap_or_else(|| json!({"reasoning": format!("parsing the JSON failed: {}", cut(t, 100))}));
    json!({"action": text(&v["action"], "skip"), "confidence": num(&v["confidence"]).unwrap_or(0.0), "reasoning": text(&v["reasoning"], ""), "key_factors": format!("[{}]", list(&v["key_factors"]).iter().map(|x| format!("'{}'", text(x, ""))).collect::<Vec<_>>().join(", "))})
}
/// Asks three times: the buyer, the seller, the decision (subscription login).
fn ask(e: &Env, args: &[&str]) -> Res<String> {
    let (coin, tf) = (args.first().unwrap_or(&"ETH"), args.get(1).unwrap_or(&"2h"));
    (e.say)(&format!("🧠 TradingAgents analysis: {coin} {tf}..."));
    if [coin, tf].iter().any(|s| s.is_empty() || s.len() > 15 || !s.bytes().all(|b| b.is_ascii_alphanumeric())) { return Err("odd symbol or interval name".into()) }      // it becomes a file name
    let llm = e.llm.ok_or("no LLM connected")?;
    let p = e.root.join(format!("data/ohlcv/{coin}USDT_{tf}.parquet"));
    let bars = if p.exists() { read_candles(&p)? } else { vec![] };
    let Some(last) = bars.last() else { return Err("TradingAgents failed: no data (no OHLCV)".into()) };
    let r = e.get("/api/regime");
    let (reg, score) = (text(&r["macro"]["regime"], "?"), |d: fn(f64) -> String| amt(&r["macro"]["score"], d));
    let closes: Vec<f64> = bars[bars.len().saturating_sub(20)..].iter().map(|b| b.close).collect();
    let side = |who: &str, want: &str, act: &str| format!("You are the {who} researcher. Look at the following data of {coin} {tf}\nand give the \"{want}\".\n\nLast price: {}\nCloses of the last 20 bars: {closes:?}\nMacro regime: {reg} (score: {})\n\nAnswer with this JSON:\n{{\n  \"action\": \"{act}\" | \"skip\",\n  \"confidence\": 0.0~1.0,\n  \"reasoning\": \"the case, at most 200 characters\",\n  \"key_factors\": [\"factor1\", \"factor2\", \"factor3\"]\n}}\n", last.close, score(|x| format!("{x:.3}")));
    let (bull, bear) = (opinion(&llm(&side("Bull", "case for entering long", "long"))?), opinion(&llm(&side("Bear", "case for short/skip", "short"))?));
    let said = |o: &Value| (num(&o["confidence"]).unwrap_or(0.0), text(&o["action"], ""), text(&o["reasoning"], ""), text(&o["key_factors"], ""));
    let (u, d) = (said(&bull), said(&bear));
    let end = opinion(&llm(&format!("You make the final decision. Weigh the views of Bull and Bear and decide.\n\nBull (confidence {:.2}): {}\nReasoning: {}\nKey factors: {}\n\nBear (confidence {:.2}): {}\nReasoning: {}\nKey factors: {}\n\nAnswer with this JSON:\n{{\n  \"action\": \"long\" | \"short\" | \"skip\",\n  \"confidence\": 0.0~1.0,\n  \"reasoning\": \"the overall judgement, at most 300 characters\",\n  \"skip_if_conflict\": true | false\n}}\n\nBasic rules:\n- if Bull or Bear is clearly ahead with confidence > 0.7, take that side\n- both weak or in conflict → skip (safety first)\n", u.0, u.1, u.2, u.3, d.0, d.1, d.2, d.3))?);
    let x = said(&end);
    let one = |mark: &str, who: &str, o: &(f64, String, String, String)| format!("{mark} {who} ({:.2}): {}\n  {}\n  factors: {}\n", o.0, o.1, cut(&o.2, 150), o.3);
    let t = format!("=== TradingAgents {coin} {tf} ===\ntimestamp: {}\ncurrent_price: ${:.4} (bar {} UTC)\nmacro: {reg} ({})\n\n{}\n{}\n⚖️ Decision: {} **{}** ({:.2})\n  {}", iso_naive((e.now * 1e6) as i64), last.close, &iso_naive((last.t * 1e6) as i64)[..16].replace('T', " "), score(|x| format!("{x:+.3}")),
        one("🐂", "Bull", &u), one("🐻", "Bear", &d), match &x.1[..] { "long" => "🟢", "short" => "🔴", "skip" => "🟡", _ => "⚪" }, x.1.to_uppercase(), x.0, cut(&x.2, 200));
    Ok(format!("```\n{}\n```", if t.chars().count() > 1900 { cut(&t, 1900) + "\n...(truncated)" } else { t }))
}

/// Runs one command and answers. Permission and lateness were checked before.
pub fn handle(cmd: &str, args: &[&str], e: &Env) {
    let r = match cmd {
        "!help" => Ok(help(e)), "!status" => Ok(status(e)), "!health" => Ok(health(e)), "!engines" => engines(e), "!positions" => positions(e),
        "!pause" => Ok(pause(e, args, "pause")), "!resume" => Ok(pause(e, args, "resume")), "!sim" => Ok(sim(e, args)), "!report" => Ok(report(e)),
        "!screenshot" => Ok(format!("Not available now: `!screenshot` — a picture of the page needs a browser and this service has none. Look at the web page itself ({}/app/).", e.base)),
        "!trades" => trades(e, args), "!events" => events(e, args), "!risk" => Ok(risk(e)), "!regime" => regime(e), "!sim_results" => sim_results(e, args), "!reconcile" => Ok(reconcile(e)), "!macro" => macros(e),
        "!halt" => Ok(state(e, args, "HALTED", "🚨")), "!reduce" => Ok(state(e, args, "REDUCING", "⚠️")), "!unhalt" => Ok(state(e, args, "ACTIVE", "✅")),
        "!ask" => ask(e, args).or_else(|x| Ok(format!("❌ {x}"))),
        _ => Ok(format!("Unknown command: `{cmd}`. See `!help`.")),
    };
    (e.say)(&r.unwrap_or_else(|x| format!("❌ error while handling the command: {x}")));
}

/// Splits a text over the limit at line breaks. A code block cut in two is closed and opened again in the next piece.
pub fn split(t: &str, limit: usize) -> Vec<String> {
    if t.chars().count() <= limit { return vec![t.into()] }
    let (mut out, mut cur, mut code): (Vec<String>, String, bool) = (vec![], String::new(), false);
    let end = |code: bool| if code { "\n```" } else { "" };
    let open = |code: bool| if code { "```\n" } else { "" };
    for line in t.split('\n') {
        // A single line longer than the limit is cut by characters
        let mut line: Vec<char> = line.chars().collect();
        while line.len() > limit - 8 {
            if !cur.trim_start_matches("```\n").is_empty() { out.push(format!("{}{}", cur.trim_end_matches('\n'), end(code))) }
            let rest = line.split_off(limit - 8);
            out.push(format!("{}{}{}", open(code), line.iter().collect::<String>(), end(code)));
            (cur, line) = (open(code).into(), rest);
        }
        let line: String = line.into_iter().collect();
        if cur.chars().count() + line.chars().count() + 1 + 4 > limit {
            if !cur.trim_start_matches("```\n").is_empty() { out.push(format!("{}{}", cur.trim_end_matches('\n'), end(code))) }
            cur = open(code).into();
        }
        cur += &format!("{line}\n");
        if line.trim_start().starts_with("```") && line.matches("```").count() % 2 == 1 { code = !code }
    }
    if !cur.trim().is_empty() { out.push(cur.trim_end_matches('\n').into()) }
    out
}

// ── messages received ──
pub enum Act<'a> { Run { cmd: String, args: Vec<&'a str>, user: &'a str }, Refuse(String) }
/// How far it has looked. The `seen` file = {"channel", "last"}.
pub struct Inbox { file: PathBuf, channel: String, allowed: HashSet<String>, last: Option<u64>, old: Option<u64> }
fn id(m: &Value) -> Option<u64> { m["id"].as_str()?.parse().ok() }
/// When the message was written (s) — it is inside the message id.
fn written(id: u64) -> f64 { ((id >> 22) + EPOCH_MS) as f64 / 1e3 }

impl Inbox {
    pub fn open(file: PathBuf, channel: &str, allowed: &str) -> Inbox {
        let v = match std::fs::read(&file) { Ok(b) => serde_json::from_slice(&b).map_err(|e| e.to_string()), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null), Err(e) => Err(e.to_string()) }
            .unwrap_or_else(|e| { eprintln!("{}: could not read how far it had read ({e}) — starting from the latest message. Commands that came before it are not run", file.display()); Value::Null });
        let last = v["last"].as_str().filter(|_| v["channel"] == channel).and_then(|s| s.parse().ok());
        Inbox { file, channel: channel.into(), allowed: allowed.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect(), last, old: None }
    }
    pub fn ready(&self) -> bool { self.old.is_some() }
    pub fn last(&self) -> u64 { self.last.unwrap_or(0) }
    fn save(&self) -> Res<()> { replace(&self.file, &json!({"channel": self.channel, "last": self.last().to_string()}).to_string()) }
    /// Once at the start: everything up to the newest message is 'from before the start'. For a channel never seen it begins there.
    pub fn begin(&mut self, newest: &[Value]) -> Res<()> {
        let old = newest.iter().filter_map(id).max().unwrap_or(0);
        if self.last.is_none() { self.last = Some(old); if let Err(e) = self.save() { self.last = None; return Err(e) } }
        self.old = Some(old);
        Ok(())
    }
    /// New messages in the order written. If the id cannot be saved, that command is not run and is looked at again next time.
    pub fn take(&mut self, batch: &[Value], now: &dyn Fn() -> f64, act: &mut dyn FnMut(Act)) -> Res<()> {
        let mut l: Vec<(u64, &Value)> = batch.iter().filter_map(|m| Some((id(m)?, m))).collect();
        if l.len() < batch.len() { eprintln!("skipped {} messages whose number could not be read", batch.len() - l.len()) }
        l.sort_by_key(|x| x.0);
        let saved = self.last;
        for (id, m) in l {
            if id <= self.last() { continue }
            let before = self.last.replace(id);
            let body = m["content"].as_str().unwrap_or("");
            if !body.starts_with('!') || m["author"]["bot"] == true || !m["webhook_id"].is_null() { continue }
            let user = m["author"]["id"].as_str().unwrap_or("");
            if !self.allowed.contains(user) { eprintln!("ignoring a command of a user who is not on the allow list: {user}"); continue }
            if let Err(e) = self.save() { self.last = before; return Err(e) }
            let mut w = body.split_whitespace();
            let cmd = w.next().unwrap_or("").to_lowercase();
            let shown = cut(&cmd, 40);
            let late = now() - written(id);
            if self.old.is_none_or(|o| id <= o) { act(Act::Refuse(format!("Too late, not run: `{shown}` — it came while the bot was off. If you still need it, send it again."))) }
            else if CONTROL.contains(&&cmd[..]) && late > LATE_S { act(Act::Refuse(format!("Too late, not run: `{shown}` — it is {:.0} minutes old. If you still need it, send it again.", late / 60.0))) }
            else { act(Act::Run { cmd, args: w.collect(), user }) }
        }
        if self.last != saved { self.save()? }
        Ok(())
    }
}

/// Seconds to rest before the next read. fails = failures in a row including this one.
pub fn pause_s(g: &Got, fails: u32) -> f64 {
    match g.code {
        200 => if g.left == Some(0.0) { g.reset.unwrap_or(EVERY).max(EVERY) } else { EVERY },
        429 => g.wait.or_else(|| num(&serde_json::from_str::<Value>(&g.body).ok()?["retry_after"])).unwrap_or(5.0).max(EVERY),
        401 | 403 | 404 => 60.0,      // wrong key or permission. 10,000 refusals in 10 minutes get the whole address blocked
        _ => (EVERY * f64::from(1u32 << fails.min(5))).min(60.0),
    }
}

/// Alert at the n-th failure in a row? A refused key at once, a broken connection after ten (a few minutes), then about once a day.
pub fn tell_at(n: u32, refused: bool) -> bool { n == if refused { 1 } else { 10 } || n % 1440 == 0 }

struct Bot { root: PathBuf, discord: String, token: String, channel: String, base: String, control: String, model: String }
impl Bot {
    /// One call to Discord. A key that slipped into the failure text is erased.
    fn call(&self, path: &str, body: Option<&Value>) -> Got {
        let mut c = format!("url = {}\nheader = {}\n", q(&format!("{}/channels/{}/messages{path}", self.discord, self.channel)), q(&format!("Authorization: Bot {}", self.token)));
        if let Some(b) = body { c += &format!("header = \"Content-Type: application/json\"\ndata-raw = {}\n", q(&b.to_string())) }
        let mut g = curl(15, &c);
        if g.code != 200 { g.body = self.hide(&g.body) }
        g
    }
    fn hide(&self, t: &str) -> String { hide(t, &[&self.token, &self.control]) }
    fn say(&self, t: &str) {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        for part in split(&self.hide(t), LIMIT) {
            // nonce = Discord recognises the same message when it is sent again after no answer came
            let nonce = format!("{:x}-{:x}", (now_s() * 1e3) as u64, SEQ.fetch_add(1, Ordering::Relaxed));
            let body = json!({"content": part, "allowed_mentions": {"parse": []}, "nonce": nonce, "enforce_nonce": true});
            for turn in 1..=4 {
                let g = self.call("", Some(&body));
                if g.code == 200 { break }
                if turn == 4 || !(matches!(g.code, 0 | 429) || g.code >= 500) { eprintln!("could not send the answer: HTTP {} {}", g.code, cut(&g.body, 200)); return }
                std::thread::sleep(Duration::from_secs_f64(pause_s(&g, 0).min(60.0)));
            }
        }
    }
    fn run(&self, cmd: &str, args: &[&str], user: &str) {
        static ONE: Mutex<()> = Mutex::new(());      // one claude at a time (they share a temp folder)
        let _one = (cmd == "!ask").then(|| ONE.lock().unwrap_or_else(|e| e.into_inner()));
        let secs = if cmd == "!report" { 90 } else { 20 };      // the screen server takes up to 60 s to make a report
        let api = |method: &str, path: &str, a: &[(&str, &str)]| answer(&curl(secs, &request(&self.base, &self.control, method, path, a)));
        let llm = |p: &str| brief::claude("claude", &self.model, p, Duration::from_secs(120));
        handle(cmd, args, &Env { root: &self.root, base: &self.base, user, now: now_s(), api: &api, llm: (!self.model.is_empty()).then_some(&llm as brief::Ask), say: &|t| self.say(t) });
    }
}
/// Hides what looks like a webhook address or token, and the very keys we hold.
pub fn hide(t: &str, keys: &[&str]) -> String { keys.iter().filter(|k| !k.is_empty()).fold(redact(t), |t, k| t.replace(k, "<hidden>")) }

pub fn run(root: &Path) -> Res<()> {
    catch_signals();
    serve(root, API, &|k| std::env::var(k).unwrap_or_default(), &|| STOP.load(Ordering::SeqCst))
}
/// discord = address of the Discord API, env = settings, stop = time to end?
pub fn serve(root: &Path, discord: &str, env: &dyn Fn(&str) -> String, stop: &dyn Fn() -> bool) -> Res<()> {
    let var = |k: &str| env(k).trim().to_string();
    let need = |k: &str| Some(var(k)).filter(|v| !v.is_empty()).ok_or(format!("{k} is empty"));
    let base = Some(var("DASHBOARD_BASE")).filter(|b| !b.is_empty()).unwrap_or("http://dashboard:8000".into());
    let bot = Arc::new(Bot { root: root.into(), discord: discord.into(), token: need("DISCORD_BOT_TOKEN")?, channel: need("DISCORD_BOT_CHANNEL_ID")?, base, control: var("CONTROL_TOKEN"), model: var("LLM_MODEL") });
    if !bot.channel.bytes().all(|b| b.is_ascii_digit()) { return Err("DISCORD_BOT_CHANNEL_ID is a number".into()) }
    let mut inbox = Inbox::open(root.join("data/discord_seen.json"), &bot.channel, &var("DISCORD_ALLOWED_USER_IDS"));
    if inbox.allowed.is_empty() { eprintln!("DISCORD_ALLOWED_USER_IDS is empty — every command is ignored") }
    eprintln!("taking Discord commands");
    let outbox = Some(var("ALERT_OUTBOX_DIR")).filter(|d| !d.is_empty()).map_or_else(|| root.join("data/alert_outbox"), PathBuf::from);
    let (mut next, mut fails) = (now_s(), 0u32);
    while !stop() {
        if now_s() < next { std::thread::sleep(Duration::from_millis(100)); continue }
        let g = bot.call(&if inbox.ready() { format!("?limit=100&after={}", inbox.last()) } else { "?limit=1".into() }, None);
        let mut full = false;
        let done = if g.code != 200 { Err(format!("HTTP {} {}", g.code, cut(&g.body, 200))) } else {
            serde_json::from_str::<Vec<Value>>(&g.body).map_err(|e| format!("odd shape of the message list: {e}")).and_then(|l| {
                if !inbox.ready() {
                    if l.is_empty() { eprintln!("not one message of the channel can be seen — unless the channel is empty, check the READ_MESSAGE_HISTORY permission") }
                    return inbox.begin(&l);
                }
                full = l.len() == 100;      // more messages are waiting
                inbox.take(&l, &now_s, &mut |a| match a {
                    Act::Refuse(t) => { eprintln!("{t}"); bot.say(&t) }
                    Act::Run { cmd, args, user } => {
                        eprintln!("{}", bot.hide(&format!("command: {cmd} {args:?} — {user}")));
                        if !SLOW.contains(&&cmd[..]) { return bot.run(&cmd, &args, user) }
                        let (bot, args, user) = (bot.clone(), args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), user.to_string());
                        std::thread::spawn(move || bot.run(&cmd, &args.iter().map(String::as_str).collect::<Vec<_>>(), &user));
                    }
                })
            })
        };
        fails = match done { Ok(()) => { if fails > 0 { eprintln!("connected again (after {fails} failed attempts)") } 0 } Err(e) => {
            if fails % 30 == 0 { eprintln!("could not read the channel: {e}") }
            if tell_at(fails + 1, matches!(g.code, 401 | 403 | 404)) {      // the webhook has another key, so this way still works
                if let Err(x) = crate::alerts::put(&outbox, now_s(), "discord", "error", &format!("Discord commands cannot be read — `!halt` is not heard either. Stop on the web page. Reason: {e}")) { eprintln!("could not leave that alert: {x}") }
            }
            fails + 1
        } };
        next = now_s() + if full && fails == 0 { pause_s(&g, 0) - EVERY } else { pause_s(&g, fails).max(if fails > 0 { EVERY * 2.0 } else { 0.0 }) };
    }
    Ok(())
}
