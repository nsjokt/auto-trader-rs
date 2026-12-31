//! Detail of one LLM judgement ledger: last judgement, holdings, exits, and the data of the pictures (running profit, map of judgements, symbol cards).
use super::{chart, round};
use crate::ctx::stamp;
use at_runtime::data::Res;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};

const CYCLES: usize = 30;
/// Bars drawn on a card: before the entry · after the exit · at least the most recent.
const BEFORE: usize = 10;
const AFTER: usize = 5;
const RECENT: usize = 30;
/// interval → symbol → seconds → [s, open, high, low, close]
type Bars = BTreeMap<&'static str, HashMap<String, BTreeMap<i64, Value>>>;

/// Joins the bars shown to the model at each judgement. At the same time the later one wins — a bar unfinished at one judgement becomes the finished one.
pub fn bars(snapshots: &[Value]) -> Bars {
    let mut out = Bars::new();
    for s in snapshots { for (coin, m) in s["snapshot"]["market"].as_object().into_iter().flatten() { for (tf, key) in [("1d", "bars_1d"), ("4h", "bars_4h")] {
        for b in m[key].as_array().into_iter().flatten() {
            let Some(t) = b[0].as_i64().map(|ms| ms.div_euclid(1000)) else { continue };
            out.entry(tf).or_default().entry(coin.clone()).or_default().insert(t, json!([t, b[1], b[2], b[3], b[4]]));
        }
    } } }
    out
}

/// A number that must be there. Counted without it, it is $0; drawn, it is the year 1970.
fn num(x: &Value, k: &str) -> Res<f64> { x[k].as_f64().ok_or_else(|| { let e = format!("a record of the ledger has no {k}"); x["coin"].as_str().map_or(e.clone(), |c| format!("{c}: {e}")) }) }
/// (number, profit, win rate) of what was closed within 90 days. now = seconds.
pub fn ninety(ev: &[Value], now: f64) -> Res<(usize, f64, Option<f64>)> {
    let mut p = vec![];
    for x in ev.iter().filter(|x| x["type"] == "exit") { if num(x, "exit_ms")? >= (now - 90.0 * 86_400.0) * 1000.0 { p.push(num(x, "pnl_usd")?) } }
    Ok((p.len(), round(p.iter().sum(), 2), (!p.is_empty()).then(|| round(p.iter().filter(|x| **x > 0.0).count() as f64 / p.len() as f64, 3))))
}

/// Symbol → decision. A symbol whose model call failed stays null — that is no decision (not a rest either).
fn decided(x: &Value) -> Map<String, Value> { x["decisions"].as_object().into_iter().flatten().filter(|d| d.1.is_object()).map(|(k, v)| (k.clone(), v.clone())).collect() }
fn side(d: &Value) -> &'static str { if d.as_f64() > Some(0.0) { "long" } else { "short" } }
fn sign(d: &Value) -> f64 { if side(d) == "long" { 1.0 } else { -1.0 } }
fn sec(ms: &Value) -> i64 { ms.as_i64().unwrap_or(0).div_euclid(1000) }      // detail checks first that it is there
fn z(ms: &Value) -> String { stamp(sec(ms) as f64) + "Z" }

pub fn detail(js: &[Value], ev: &[Value], st: &Value, snapshots: &[Value], now: f64, us: bool) -> Res<Value> {

    for p in st["positions"].as_object().into_iter().flatten().map(|p| p.1) { for k in ["entry_ms", "direction"] { num(p, k)?; } }
    for e in ev.iter().filter(|e| e["type"] == "exit") { for k in ["entry_ms", "exit_ms", "direction", "pnl_usd"] { num(e, k)?; } }
    let (null, joined) = (json!({}), bars(snapshots));
    let last = js.last().unwrap_or(&null);
    let of = |kind: &'static str| ev.iter().filter(move |e| e["type"] == kind);
    let entered: HashMap<&str, &Value> = of("entry").filter_map(|e| Some((e["position"]["trade_id"].as_str()?, &e["cycle"]))).collect();
    let why = |p: &Value| entered.get(p["trade_id"].as_str().unwrap_or("")).and_then(|c| js.iter().rev().find(|j| j["cycle"] == **c)).and_then(|j| j["decisions"][p["coin"].as_str()?]["reason"].as_str()).unwrap_or("");
    let mut held: Vec<&Value> = st["positions"].as_object().into_iter().flatten().map(|p| p.1).collect();
    held.sort_by_key(|p| p["entry_ms"].as_i64());
    let open: Vec<Value> = held.iter().map(|p| json!({"coin": p["coin"], "side": side(&p["direction"]), "mode": p["mode"], "confidence": p["confidence"], "entry_at": z(&p["entry_ms"]), "entry_px": p["entry_px"], "reason": why(p)})).collect();
    let mut exits: Vec<&Value> = of("exit").collect();
    exits.reverse();
    let (n, pnl, win) = ninety(ev, now)?;
    // The US ledger runs once a day, so it spans weekends and holidays (four days); the others run every four hours (five hours)
    let day = 86_400.0;
    let at = last["cycle"].as_str().and_then(|c| at_runtime::replay::parse_iso(&if c.len() == 10 { format!("{c}T00:00:00") } else { c.into() }).ok()).map(|v| v as f64 / 1e6);
    let fresh = at.is_some_and(|t| if us { (now / day).floor() - (t / day).floor() <= 4.0 } else { now - t < 5.0 * 3600.0 });
    let coin = open.first().map(|p| &p["coin"]);
    let pend = &st["pending"];
    let waiting: Vec<(String, Value)> = decided(pend).into_iter().filter(|(_, d)| d["direction"] == "long" || d["direction"] == "short").collect();

    // ── pictures ──
    let tf = if joined.contains_key("4h") { "4h" } else { "1d" };
    let around = |coin: &Value, span: Option<(i64, Option<i64>)>| -> Vec<&Value> {
        let b: Vec<(&i64, &Value)> = joined.get(tf).and_then(|b| b.get(coin.as_str()?)).into_iter().flatten().collect();
        let after = |t: i64| b.iter().position(|x| *x.0 > t).unwrap_or(b.len());
        let recent = b.len().saturating_sub(RECENT);
        let (i, j) = match span {
            None => (recent, b.len()),
            Some((from, None)) => (after(from).saturating_sub(1 + BEFORE).min(recent), b.len()),      // so that one just opened shows what is around it too
            Some((from, Some(to))) => (after(from).saturating_sub(1 + BEFORE), (after(to) + AFTER).min(b.len())),
        };
        b[i..j].iter().map(|x| x.1).collect()
    };
    let pct = |p: &Value, px: Option<f64>| px.zip(p["entry_px"].as_f64()).map(|(x, e)| round((x / e - 1.0) * 100.0 * sign(&p["direction"]), 2));
    let mut cards: Vec<Value> = held.iter().map(|p| {
        let b = around(&p["coin"], Some((sec(&p["entry_ms"]), None)));
        json!({"coin": p["coin"], "status": "open", "side": side(&p["direction"]), "mode": p["mode"], "confidence": p["confidence"], "reason": why(p), "entry": {"t": sec(&p["entry_ms"]), "px": p["entry_px"]}, "pct": pct(p, b.last().and_then(|x| x[4].as_f64())), "bars": b})
    }).collect();
    for (coin, d) in &waiting {
        if let Some(c) = cards.iter_mut().find(|c| c["status"] == "open" && c["coin"] == *coin && c["side"] == d["direction"]) { c["next"] = json!("hold"); continue }      // the same direction is not a new position
        cards.push(json!({"coin": coin, "status": "pending", "side": d["direction"], "mode": d["mode"], "for": pend["for"], "confidence": d["confidence"], "reason": d["reason"].as_str().unwrap_or(""), "bars": around(&json!(coin), None)}));
    }
    cards.extend(exits.iter().take(6).map(|e| json!({"coin": e["coin"], "status": "exit", "side": side(&e["direction"]), "mode": e["mode"], "confidence": e["confidence"], "reason": why(e), "bars": around(&e["coin"], Some((sec(&e["entry_ms"]), Some(sec(&e["exit_ms"]))))),
        "entry": {"t": sec(&e["entry_ms"]), "px": e["entry_px"]}, "exit": {"t": sec(&e["exit_ms"]), "px": e["exit_px"], "reason": e["reason"]}, "pct": pct(e, e["exit_px"].as_f64()), "pnl_usd": round(e["pnl_usd"].as_f64().unwrap_or(0.0), 2)})));
    let window = &js[js.len().saturating_sub(CYCLES)..];
    let mut cells: BTreeMap<String, Map<String, Value>> = window.iter().flat_map(|j| j["decisions"].as_object().into_iter().flatten().map(|d| (d.0.clone(), Map::new()))).collect();
    let mut marks = cells.clone();
    for j in window { for (c, d) in decided(j) { if let (Some(m), Some(k)) = (cells.get_mut(&c), j["cycle"].as_str()) { m.insert(k.into(), json!({"d": d["direction"].as_str().unwrap_or("flat"), "c": d["confidence"]})); } } }
    for e in ev.iter().filter(|e| (e["type"] == "entry" || e["type"] == "exit") && window.iter().any(|j| j["cycle"] == e["cycle"])) {
        if let (Some(m), Some(k)) = (e["coin"].as_str().and_then(|c| marks.get_mut(c)), e["cycle"].as_str()) { m.insert(k.into(), e["type"].clone()); }
    }
    let equity: Vec<Value> = of("mark").map(|e| {
        // If even one holding has no price, the open profit of that point is unknown
        let (r, u) = (e["realized_usd"].as_f64(), e["unrealized_usd"].as_object().and_then(|m| m.values().map(Value::as_f64).sum::<Option<f64>>()));
        json!({"cycle": e["cycle"], "realized": r.map(|r| round(r, 2)), "unrealized": u.map(|u| round(u, 2)), "total": r.zip(u).map(|(r, u)| round(r + u, 2))})
    }).collect();

    Ok(json!({"open": open, "n90": n, "pnl90": pnl, "winrate90": win, "fresh": fresh,
        "exits": exits.iter().take(10).map(|e| json!({"coin": e["coin"], "side": side(&e["direction"]), "mode": e["mode"], "entry_at": z(&e["entry_ms"]), "exit_at": z(&e["exit_ms"]), "exit_reason": e["reason"], "pnl_usd": round(e["pnl_usd"].as_f64().unwrap_or(0.0), 2), "reason": why(e)})).collect::<Vec<_>>(),
        "last": {"cycle": last["cycle"], "status": last["status"], "llm": last["llm"], "decisions": decided(last), "failures": last["failures"].as_object().cloned().unwrap_or_default()},
        "chart": if us { json!({"strat": "stocks", "coin": coin.unwrap_or(&json!("")), "ex": "equity"}) } else { json!({"strat": at_engines::registry::JUDGE_CHART, "coin": coin.unwrap_or(&json!("BTC")), "ex": "binance"}) },
        "viz": {"bar_tf": (!joined.is_empty()).then_some(tf), "equity": equity, "map": {"cycles": window.iter().map(|j| &j["cycle"]).collect::<Vec<_>>(), "coins": cells.keys().collect::<Vec<_>>(), "cells": cells, "marks": marks}, "cards": cards}}))
}

/// Bars of one interval. step = spacing of consecutive bars (s), 0 = not checked because of market holidays.
fn frame(tf: &str, rows: &Value, step: f64) -> Value {
    let read = || -> Res<Vec<[f64; 5]>> {
        let mut out: Vec<[f64; 5]> = vec![];
        for (i, r) in rows.as_array().filter(|l| !l.is_empty()).ok_or("no bars came in this round")?.iter().enumerate() {
            let x: Vec<f64> = (0..5).filter_map(|k| r[k].as_f64()).collect();
            let b = <[f64; 5]>::try_from(x).ok().map(|[ms, o, h, l, c]| [(ms / 1000.0).floor(), o, h, l, c]);
            out.push(b.filter(|b| b[1..].iter().all(|x| *x > 0.0) && b[2] >= b[3] && out.last().is_none_or(|p| p[0] < b[0])).ok_or_else(|| format!("bar {} is odd", i + 1))?);
        }
        Ok(out)
    };
    let b = match read() { Ok(b) => b, Err(e) => return json!({"tf": tf, "bars": [], "error": e}) };
    let ind = if step > 0.0 && b.windows(2).any(|w| w[1][0] - w[0][0] != step) { Err("there is a hole between the bars, so it is not calculated".into()) } else { chart::last_values(&b) };
    let mut out = json!({"tf": tf, "bars": b.iter().map(|b| json!([b[0] as i64, b[1], b[2], b[3], b[4]])).collect::<Vec<_>>()});
    match ind { Ok(v) => out["ind"] = v, Err(e) => out["ind_error"] = json!(e) }
    out
}

/// The data one judgement saw at that time. Only from the saved snapshot — no present prices are mixed in and no profit is given. null = a value that cycle did not have. None when the symbol is not there.
pub fn seen(snap: &Value, judged: &Value, coin: &str, us: bool) -> Option<Value> {
    let m = snap["market"].get(coin).filter(|m| m.is_object())?;
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), String::from);
    let d = Some(&judged["decisions"][coin]).filter(|d| d.is_object());
    let failure = d.is_none().then(|| if judged.is_null() { "no record of the decision".into() } else { [&judged["failures"][coin], &judged["error"]].into_iter().find(|v| !v.is_null()).map_or("no reason is written".into(), text) });
    let mut also = vec![];
    if let Some(b) = snap.get("bluesky") {
        let n = |k: &str| b[coin][k].as_array().map(Vec::len);
        also.push(match (n("top_engaged"), n("latest")) { (Some(a), Some(b)) => format!("Bluesky posts ({a} with the most reactions · {b} newest)"), _ => "that no Bluesky posts were found".into() });
    }
    if judged["positions_shown"].is_object() { also.push("the position held then".into()) }
    let mut out = json!({"coin": coin, "shown": snap["bars_missing"].is_null(),      // the US ledger does not call the model when even one symbol lacks bars (at-jobs us.rs)
        "asof": snap["asof"].as_str(), "failure": failure, "also": also,
        "decision": d.map(|d| json!({"direction": d["direction"], "mode": d["mode"], "confidence": d["confidence"], "reason": d["reason"].as_str()})),
        "news": snap["news"].as_array().map(|l| l.iter().map(|n| json!({"source": n["source"].as_str(), "title": n["title"].as_str(), "published": n["published"].as_str()})).collect::<Vec<_>>()),
        "missing": snap["errors"].as_object().map(|e| e.iter().chain(snap["bars_missing"].as_object().into_iter().flatten()).map(|(k, v)| json!([k, text(v)])).collect::<Vec<_>>())});
    let day = 86_400.0;
    if us {
        out["frames"] = json!([frame("1d", &m["bars_1d"], 0.0), frame("1w", &m["bars_1w"], 7.0 * day)]);
        out["macro"] = ["^VIX", "^TNX", "DX-Y.NYB"].iter().map(|k| json!([k, snap["macro"][k].as_array().and_then(|l| l.last()).and_then(Value::as_f64)])).collect();
        out["next_earnings"] = json!(m["next_earnings"].as_str());
    } else {
        out["frames"] = json!([frame("4h", &m["bars_4h"], day / 6.0), frame("1d", &m["bars_1d"], day)]);
        for k in ["funding", "oi", "long_short"] { out[k] = json!(m[k].as_f64()) }
        out["fear_greed"] = json!(snap["fear_greed"]["value"].as_f64().map(|v| json!({"value": v, "label": snap["fear_greed"]["label"].as_str()})));
    }
    Some(out)
}
