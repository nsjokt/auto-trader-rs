//! Verdicts of the operations screen: values read → items {key, section, label, level, detail, at}. Thresholds and wording are here and nowhere else.
use super::comma;
use at_runtime::{data::Res, replay::parse_iso};
use serde_json::{json, Value};

/// What a line says about something this copy never ran — not a warning.
pub const NOT_HERE: &str = "not running here";
/// What the wallet lines say until the first trade.
pub const NO_TRADE: &str = "no trade yet, so no wallet written";
const DAY: f64 = 86_400.0;
const SECTIONS: [&str; 10] = ["bot", "log", "job", "wallet", "margin", "parity", "engine", "observation engine", "kimp", "market data"];

fn it(key: &str, section: &str, label: &str, level: &str, detail: String) -> Value { json!({"key": key, "section": section, "label": label, "level": level, "detail": detail, "at": null}) }
/// Verdict code → the word on the screen. An unknown one as it is.
fn ko(s: &Value) -> &str {
    match s.as_str().unwrap_or("") { "OK" | "ok" => "fine", "STALE" | "stale" => "late", "UNKNOWN" => "unknown (too few records)", "NOT_MONITORABLE" => "not watched", "failed" => "failed", "partial" => "partly failed", "missed" => "missed", "duplicate" => "repeated",
        "active" => "on", "off" => "off", "none" => "none", "bad" => "does not match", "error" => "error", s => s }
}
fn hours_ago(d: &Value) -> String { d["age_h"].as_f64().map_or(String::new(), |a| format!(" · {a:.1} h ago")) }
fn list(v: &Value) -> impl Iterator<Item = &Value> { v.as_array().into_iter().flatten() }
fn table(v: &Value) -> impl Iterator<Item = (&String, &Value)> { v.as_object().into_iter().flatten() }
fn joined<'a>(l: impl Iterator<Item = &'a Value>) -> String { l.filter_map(Value::as_str).collect::<Vec<_>>().join(", ") }

/// Red → yellow → green → grey; within a colour by section.
pub fn sorted(mut v: Vec<Value>) -> Vec<Value> {
    let at = |l: &[&str], x: &Value| l.iter().position(|s| x == s).unwrap_or(l.len());
    v.sort_by_key(|i| (at(&["red", "yellow", "green", "gray"], &i["level"]), at(&SECTIONS, &i["section"])));
    v
}

pub fn bot(h: &Value) -> Vec<Value> {
    let b = &h["processes"]["bot"];
    let mut d = vec![b["age_s"].as_f64().map_or("no status file".into(), |a| format!("{a} s ago"))];
    if let Some(c) = h["capital"].as_f64() { d.push(format!("capital ${}", comma(c, 0))) }
    let issues = joined(list(&b["issues"]));
    let good = b["alive"] == true && issues.is_empty();
    if !issues.is_empty() { d.push(issues) }
    let n = h["errors_24h_count"].as_u64().unwrap_or(0);
    let err = match h["errors_error"].as_str() { Some(e) => ("yellow", format!("{n} lines · {e}")), None => (if n > 0 { "yellow" } else { "green" }, format!("{n} lines (at most 10 shown)")) };
    vec![it("bot", "bot", "Alerts · account watch", if good { "green" } else { "red" }, d.join(" · ")), it("errors_24h", "log", "Latest problem lines", err.0, err.1)]
}

/// Unmanaged positions · jobs.
pub fn fresh(f: &Value) -> Vec<Value> {
    let bad = joined(list(&f["unmanaged"]["bad"]));
    let (level, detail) = if let Some(e) = f["unmanaged"]["error"].as_str() { ("yellow", format!("could not check — {e}")) } else if bad.is_empty() { ("green", format!("all managed ({} engines)", f["unmanaged"]["n"])) } else { ("red", bad) };
    let mut out = vec![it("unmanaged", "bot", "Unmanaged positions (exits not watched)", level, detail)];
    let d = &f["basiswatch"];
    out.push(it("basiswatch", "job", "basis watch", match d["status"].as_str() { Some("STALE") => "yellow", Some("OK") => "green", _ => "gray" }, ko(&d["status"]).to_string() + &hours_ago(d)));
    out.extend(table(&f["jobs"]).map(|(n, j)| it(&format!("job:{n}"), "job", n, match j["status"].as_str() { Some("STALE") => "red", Some("OK") => "green", _ => "gray" }, ko(&j["status"]).to_string() + &hours_ago(j))));
    out
}

/// traded = a coin engine has traded in this copy. Before that no wallet has been written, so an empty list is what it should be.
pub fn wallets(w: &Value, now: f64, traded: bool) -> Vec<Value> {
    if !traded && w["wallets"].as_array().is_some_and(Vec::is_empty) && w["at"].as_f64().is_some_and(|at| now - at <= 7200.0) { return vec![it("wallets", "wallet", "Wallet file", "gray", NO_TRADE.into())] }
    let l = w["wallets"].as_array().filter(|l| !l.is_empty());
    let Some((l, at)) = l.zip(w["at"].as_f64()) else { return vec![it("wallets", "wallet", "Wallet file", "yellow", if w["available"] == true { "no list of wallets or no update time".into() } else { w["error"].as_str().unwrap_or("none").into() })] };
    let mut out = if now - at > 7200.0 { vec![it("wallets", "wallet", "Wallet file", "yellow", format!("last update {:.1} h ago", (now - at) / 3600.0))] } else { vec![] };
    out.extend(l.iter().map(|w| {
        let key = w["key"].as_str().unwrap_or("?");
        let who = match joined(list(&w["engines"])) { s if s.is_empty() => key.to_string(), s => s };
        let label = match key.split_once(':') { Some((v, _)) => format!("{who} ({})", v.trim_start_matches("paper_")), None => who };
        let (Some(have), Some(need), Some(top)) = (w["have_usd"].as_f64(), w["need_usd"].as_f64(), w["topup_usd"].as_f64()) else { return it(&format!("wallet:{key}"), "wallet", &label, "yellow", "could not read the amounts".into()) };
        let more = if top != 0.0 { format!(" · top-up ${}", comma(top, 2)) } else { String::new() };
        it(&format!("wallet:{key}"), "wallet", &label, if have < need || top > 0.0 { "red" } else { "green" }, format!("have ${} / need ${}{more}", comma(have, 2), comma(need, 2)))
    }));
    out
}

/// One engine = a parity line and a running line. why = reason of the halt.
pub fn engine(name: &str, label: &str, status: &str, badge: &str, why: Option<&str>) -> [Value; 2] {
    let paused = status == "paused";
    [it(&format!("parity:{name}"), "parity", label, match badge { "bad" => "red", "stale" | "error" => "yellow", _ => "green" }, format!("parity {}", ko(&json!(badge)))),
     it(&format!("engine:{name}"), "engine", label, if paused { "yellow" } else { "green" }, if paused { format!("paused — {}", why.filter(|w| !w.is_empty()).unwrap_or("no reason")) } else { ko(&json!(status)).into() })]
}

/// The last judgement of a judgement ledger. For US stocks only the date (that day's session) is recorded.
pub fn judge(name: &str, last: Option<&Value>, now: f64) -> Value {
    let file = format!("LLM decisions ({})", name.trim_start_matches(crate::ledger::FILES));      // an instruction file
    let (label, stale) = match name { "live_judge" => ("LLM decisions (coins)", 5.0 * 3600.0), "live_judge_us" => ("LLM decisions (US stocks)", 4.0 * DAY), "live_judge_pos" => ("LLM decisions (coins · position data)", 5.0 * 3600.0), "live_judge_sns" => ("LLM decisions (coins · Bluesky)", 5.0 * 3600.0), _ => (file.as_str(), 5.0 * 3600.0) };
    let key = format!("judge:{name}");
    let Some((c, st)) = last.and_then(|j| Some((j["cycle"].as_str()?, &j["status"]))) else { return it(&key, "observation engine", label, "gray", "no records".into()) };
    let day = c.len() <= 10;
    let Ok(t) = parse_iso(&if day { format!("{c}T00:00:00") } else { c.into() }).map(|us| us as f64 / 1e6) else { return it(&key, "observation engine", label, "yellow", format!("could not read the time of the decision: {c}")) };
    let when = if day { format!("{c} US session") } else { let k = crate::ctx::stamp(t + 9.0 * 3600.0); format!("{}/{} {} KST", &k[5..7], &k[8..10], &k[11..16]) };
    let mut i = it(&key, "observation engine", label, if now - t > stale || *st == "failed" { "yellow" } else { "green" }, format!("last decision {when} · {}", ko(st)));
    i["at"] = json!(c);
    i
}

/// (kimp per symbol — the reason when it is not known, is the exchange rate an old daily value)
pub type Kimps = (Vec<(String, Res<f64>)>, bool);
/// None = no such engine runs here.
pub fn kimp(l: &Res<Option<Kimps>>) -> Value {
    let (level, detail) = match l { Ok(None) => ("gray", NOT_HERE.into()), Ok(Some((l, old))) => (if *old || l.iter().any(|x| x.1.is_err()) { "yellow" } else { "green" }, l.iter().map(|(c, k)| match k { Ok(k) => format!("{c} {:+.2}%", k * 100.0), Err(e) => format!("{c} not available ({e})") }).collect::<Vec<_>>().join(" · ") + if *old { " · exchange rate is an old daily value (the live source failed)" } else { "" }), Err(e) => ("yellow", format!("query failed — {e}")) };
    it("kimp", "kimp", "Current kimp values", level, detail)
}

/// The record the desk writes every minute (data/exec_timing.json): free memory and slowed engines.
pub fn timing(t: &Value, now: f64) -> Vec<Value> {
    if let Some(e) = t["error"].as_str().filter(|_| t["available"] != true) { return vec![it("exec_timing", "engine", "Memory · degraded record", "yellow", e.into())] }
    if t["available"] != true { return vec![it("exec_timing", "engine", "Memory · degraded record", "gray", "no record file".into())] }
    if t["updated"].as_f64().is_none_or(|u| now - u > 300.0) { return vec![it("exec_timing", "engine", "Memory · degraded record", "yellow", "the record stopped (unchanged for over 5 min)".into())] }
    let mut out = vec![];
    if let (Some(a), Some(all)) = (t["mem"]["available_mb"].as_f64(), t["mem"]["total_mb"].as_f64().filter(|x| *x > 0.0)) {
        let free = a / all;      // when it runs out the container is killed
        out.push(it("mem", "bot", "Free memory", if free < 0.07 { "red" } else if free < 0.15 { "yellow" } else { "green" }, format!("{} / {} MB ({:.0}%)", comma(a, 0), comma(all, 0), free * 100.0)));
    } else { out.push(it("mem", "bot", "Free memory", "yellow", "not measured".into())) }
    if !t["degraded"].is_object() { out.push(it("degraded", "engine", "Degraded engines", "yellow", "could not check".into())); return out }
    let bad: Vec<Value> = table(&t["degraded"]).map(|(n, d)| { let mut i = it(&format!("degraded:{n}"), "engine", &format!("Degraded engine {n}"), "yellow", d["reason"].as_str().unwrap_or("").into()); i["at"] = json!(d["since"].as_f64().map(|t| crate::ctx::stamp(t) + "Z")); i }).collect();
    out.extend(if bad.is_empty() { vec![it("degraded", "engine", "Degraded engines", "green", "none degraded".into())] } else { bad });
    out
}

/// /status and /venues of the quote service → a summary. All bars, books and prices of the operating engines come from there.
pub fn feed(rows: &Value, venues: &Value) -> Res<Value> {
    let rows = rows.as_array().filter(|_| venues.is_object()).ok_or("market data service: unknown answer")?;
    if rows.is_empty() { return Err("market data service: collects no bars at all".into()) }
    // counting a row with a missing field as 0 turns blocked bars green
    if let Some(r) = rows.iter().find(|r| !r["stale"].is_boolean() || ["conflicts", "rejected", "errors_run"].iter().any(|k| !r[*k].is_i64())) { return Err(format!("market data service: the row of {} lacks a field", r["inst_id"].as_str().unwrap_or("?"))) }
    let sum = |k: &str| rows.iter().filter_map(|r| r[k].as_i64()).sum::<i64>();
    let stale: Vec<String> = rows.iter().filter(|r| r["stale"] == true).map(|r| format!("{} {}", r["inst_id"].as_str().unwrap_or("?"), r["tf"].as_str().unwrap_or("?"))).collect();
    let paused: Vec<&String> = table(venues).filter(|v| !matches!(v.1["paused"], Value::Null | Value::Bool(false))).map(|v| v.0).collect();
    let failing = rows.iter().filter(|r| r["errors_run"].as_i64() >= Some(3)).count();
    // the daily closes against a second source: only series of a market that has one carry it
    let second = || rows.iter().map(|r| &r["second_source"]).filter(|s| !s.is_null());
    if second().any(|s| !s["days"].is_array() || !s["dead"].is_boolean()) { return Err("market data service: could not read the comparison with the second source".into()) }
    let differs: Vec<String> = rows.iter().flat_map(|r| list(&r["second_source"]["days"]).filter(|d| d["outcome"] == "different").map(|d| format!("{} {}", r["inst_id"].as_str().unwrap_or("?"), d["day"].as_str().unwrap_or("?")))).collect();
    let unchecked = second().filter(|s| s["dead"] == true).count();
    Ok(json!({"differs": differs, "unchecked": unchecked, "ok": stale.is_empty() && paused.is_empty() && failing == 0, "series": rows.len(), "stale": stale, "paused": paused, "conflicts": sum("conflicts"), "rejected": sum("rejected"), "errors_run": failing}))
}
pub fn marketdata(m: &Value) -> Value {
    if m["series"].is_null() { return it("marketdata", "market data", "Market data service", "red", format!("no answer — {}", m["reason"].as_str().unwrap_or("?"))) }
    let mut d = format!("{} series · bars that came again with another value {} times (not saved) · rejected {}", m["series"], m["conflicts"], m["rejected"]);
    let (stale, paused) = (list(&m["stale"]).count(), joined(list(&m["paused"])));
    if stale > 0 { d += &format!(" · late {stale}") }
    if !paused.is_empty() { d += &format!(" · clock stopped {paused}") }
    if m["errors_run"] != 0 { d += &format!(" · {} failed in a row", m["errors_run"]) }
    let differs = joined(list(&m["differs"]));
    if !differs.is_empty() { d += &format!(" · close differs from the second source {differs}") }
    if m["unchecked"] != 0 { d += &format!(" · {} symbols not compared with the second source", m["unchecked"]) }
    it("marketdata", "market data", "Market data service", if m["ok"] == true && m["conflicts"] == 0 && m["rejected"] == 0 && differs.is_empty() && m["unchecked"] == 0 { "green" } else { "yellow" }, d)
}

/// The margin watch (a file written every minute). Red = still for over 5 minutes, cannot be judged, or less than 30 % from liquidation.
pub fn margin(m: &Value) -> Value {
    if m["available"] != true { return it("margin", "margin", "Margin watch", "yellow", m["error"].as_str().unwrap_or("no status file").into()) }
    if !m["venues"].is_object() { return it("margin", "margin", "Margin watch", "red", "the status file has no table of wallets".into()) }
    let age = m["age_s"].as_f64().unwrap_or(f64::INFINITY);
    if age > 300.0 { return it("margin", "margin", "Margin watch", "red", if age.is_finite() { format!("watch stopped — {age:.0} s ago (check the desk)") } else { "could not read the time of the watch (check the desk)".into() }) }
    let (mut bad, mut near): (Vec<&str>, Vec<(f64, String)>) = (vec![], vec![]);
    for (n, v) in table(&m["venues"]) {
        let n = n.trim_start_matches("paper_futures_");
        if v["ok"] != true || list(&v["positions"]).any(|p| p["liq_distance_pct"].as_f64().is_none()) { bad.push(n); continue }
        if let Some(d) = list(&v["positions"]).filter_map(|p| p["liq_distance_pct"].as_f64()).min_by(f64::total_cmp) { near.push((d, format!("{n} {:.2}x · {d:.0}% to liquidation", v["effective_leverage"].as_f64().unwrap_or(0.0)))) }
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let red = !bad.is_empty() || near.first().is_some_and(|x| x.0 < 30.0);
    let far = if near.is_empty() { "no open positions".into() } else { near.iter().map(|x| &x.1[..]).collect::<Vec<_>>().join(" | ") };
    it("margin", "margin", "Margin (distance to liquidation)", if red { "red" } else { "green" }, if bad.is_empty() { far } else { format!("unknown: {} · {far}", bad.join(", ")) })
}

// ── freshness ──
/// Age of a product (hours) → verdict. up = hours since the start — on a machine just started, not having run yet is normal.
pub fn verdict(age: Option<f64>, limit: f64, up: Option<f64>) -> &'static str {
    match age { Some(a) if up.is_none_or(|u| u >= limit) => if a > limit { "STALE" } else { "OK" }, _ => "UNKNOWN" }
}
