//! Summary, stock book and exposure of one engine.
use super::round;
use crate::ledger::{first, meta, side};
use at_runtime::data::Res;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};

/// pct = profit % per trade (unknown ones left out). Without a trade, mean and win rate are empty.
pub fn stats(pnl: &[f64], pct: &[f64], alloc: Option<f64>) -> Value {
    let (n, sum, wins) = (pnl.len(), round(pnl.iter().sum(), 2), pnl.iter().filter(|p| **p > 0.0).count());
    let avg = |v: &[f64]| (!v.is_empty()).then(|| round(v.iter().sum::<f64>() / v.len() as f64, 2));
    with_alloc(json!({"n": n, "pnl_usd": sum, "wins": wins, "winrate": (n > 0).then(|| round(wins as f64 / n as f64, 3)), "avg_pnl_usd": avg(pnl), "worst_pnl_usd": pnl.iter().copied().min_by(f64::total_cmp).map(|v| round(v, 2)), "avg_pct": avg(pct)}), alloc)
}
/// Profit % = profit ÷ allocated capital. Empty (not 0 %) when the allocation is unknown.
pub fn with_alloc(mut s: Value, alloc: Option<f64>) -> Value {
    let alloc = alloc.filter(|a| *a != 0.0);
    s["pnl_pct"] = json!(alloc.map(|a| round(s["pnl_usd"].as_f64().unwrap_or(0.0) / a * 100.0, 2)));
    s["alloc_usd"] = json!(alloc);
    s
}
/// Engine → allocated capital = the sum of wallets that engine uses alone. A shared wallet is left out, because nothing says how to split it.
pub fn allocations(wallets: &Value) -> HashMap<String, f64> {
    let mut out: HashMap<String, f64> = HashMap::new();
    for w in wallets["wallets"].as_array().into_iter().flatten() {
        if let Some([e]) = w["engines"].as_array().map(Vec::as_slice) { let a = out.entry(e.as_str().unwrap_or("").into()).or_default(); *a = round(*a + w["need_usd"].as_f64().unwrap_or(f64::NAN), 2); }
    }
    out.retain(|_, a| a.is_finite());      // with even one wallet unknown, that engine's allocation is unknown
    out
}

/// Stock state file → {stats, positions, trades}. from = from this date on ("" = all).
/// Profit = equity at the end − at the start of the period − the virtual cash interest (not earned by the strategy). There is no profit per order.
pub fn equity(st: &Value, engine: &str, from: &str) -> Value {
    let all = st["trades"].as_array().map_or(&[][..], Vec::as_slice);
    let day = |v: &Value| v.as_str().map(|d| format!("{d}T00:00:00Z"));
    let trades: Vec<Value> = all.iter().filter(|t| t["date"].as_str().unwrap_or("") >= from).rev().map(|t| json!({"opened_at": day(&t["date"]), "closed_at": day(&t["date"]), "symbol": t["ticker"], "side": side(t, "side", "side"),
        "size_usd": t["delta_usd"].as_f64().map(f64::abs), "pnl_usd": null, "pnl_pct": null, "entry_price": t["price"], "exit_price": null, "reason": "rebalance"})).collect();
    let curve: Vec<(&str, f64)> = st["equity_curve"].as_array().into_iter().flatten().filter_map(|c| Some((c[0].as_str()?, c[1].as_f64()?))).collect();
    let part: Vec<f64> = curve.iter().filter(|c| c.0 >= from).map(|c| c.1).collect();
    let (interest, start) = (st["floor_income_usd"].as_f64().unwrap_or(0.0),      // an old file from before interest was recorded — the engine reads it as 0 too
        st["initial_capital"].as_f64().filter(|v| *v != 0.0));
    let pnl = match (part.first(), part.last()) {
        (Some(a), Some(z)) if part.len() == curve.len() => z - start.unwrap_or(*a) - interest,
        // shortcut: interest is split by the number of steps on the curve, have the trading program record it per day when it must be exact
        (Some(a), Some(z)) if part.len() > 1 => z - a - interest * (part.len() - 1) as f64 / (curve.len() - 1) as f64,
        _ => 0.0,
    };
    // Symbol → (quantity, amount bought, day the present holding was first bought). Under 1 % left = all sold (costs are taken off the sale, so it is not exactly 0)
    let mut lots: BTreeMap<&str, (f64, f64, &Value)> = BTreeMap::new();
    for t in all {
        let (Some(s), Some(px), usd) = (t["ticker"].as_str(), t["price"].as_f64().filter(|p| *p > 0.0), t["delta_usd"].as_f64().unwrap_or(0.0)) else { continue };
        let l = lots.entry(s).or_insert((0.0, 0.0, &Value::Null));
        let q = l.0 + usd / px;
        *l = if usd > 0.0 { (q, l.1 + usd, if l.0 <= 0.0 { &t["date"] } else { l.2 }) } else if q <= l.0 * 0.01 { (0.0, 0.0, &Value::Null) } else { (q, l.1 * q / l.0, l.2) };
    }
    let held: BTreeMap<&String, f64> = st["shares"].as_object().into_iter().flatten().filter_map(|(s, n)| Some((s, n.as_f64().filter(|n| *n != 0.0)?))).collect();
    let positions: Vec<Value> = held.iter().map(|(s, n)| {
        let l = lots.get(s.as_str()).filter(|l| l.0 > 0.0);
        let entry = l.map(|l| round(l.1 / l.0, 4));
        json!({"position_id": format!("{engine}:{s}"), "engine": engine, "symbol": s, "side": "long", "size_usd": entry.map(|e| round(n * e, 2)), "opened_at": l.and_then(|l| day(l.2)), "entry_price": entry, "sl_price": null, "tp_price": null})
    }).collect();
    let mut s = stats(&[], &[], None);
    s["n"] = json!(trades.len());
    s["pnl_usd"] = json!(round(pnl, 2));
    json!({"stats": with_alloc(s, start), "positions": positions, "trades": trades})
}

/// Adds the price now. Unknown = empty, with the reason (price_error).
pub fn mark(p: &mut Value, px: Res<f64>) {
    let px = crate::ctx::told(p, "price_error", px);
    let sign = match p["side"].as_str() { Some("long") => Some(1.0), Some("short") => Some(-1.0), _ => None };
    let pct = px.zip(p["entry_price"].as_f64().filter(|e| *e != 0.0)).zip(sign).map(|((x, e), s)| round(s * (x / e - 1.0) * 100.0, 2));
    p["last_price"] = json!(px);
    p["unrealized_pct"] = json!(pct);
    p["unrealized_usd"] = json!(pct.zip(p["size_usd"].as_f64()).map(|(v, u)| round(v / 100.0 * u, 2)));
}

/// Entry amounts of open positions by (asset class, currency). open = ledger rows, legs = engine → legs of the roster, stock = stock holdings.
/// A leg, side or amount that is unknown is counted apart as unknown — not mixed into the totals.
pub fn exposure(open: &[Map<String, Value>], legs: &HashMap<String, Value>, stock: &[Value]) -> Value {
    let mut sum: BTreeMap<(&str, &str), [f64; 4]> = BTreeMap::new();      // long · short · count · hedge legs among them
    let (mut n, mut lost) = (0, 0.0);
    let place = |l: &Value, sym: &str| -> (&'static str, &'static str) {
        let won = if l["market"] == "equity" { sym.ends_with(".KS") || sym.ends_with(".KQ") } else { ["upbit", "bithumb"].iter().any(|v| l["venue"] == *v) };
        match (l["market"] == "equity", won) { (true, true) => ("equity", "KRW"), (true, false) => ("equity", "USD"), (false, true) => ("crypto", "KRW"), _ => ("crypto", "USDT") }
    };
    for (r, eq) in open.iter().map(|r| (r, false)).chain(stock.iter().filter_map(|p| Some((p.as_object()?, true)))) {
        let by = legs.get(r["engine"].as_str().unwrap_or("")).and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        let role = |k: &str| by.iter().find(|l| l["role"] == k);
        let (sym, st) = (r["symbol"].as_str().unwrap_or(""), r.get("engine_state").map_or(json!({}), meta));
        let parts: Option<Vec<(&Value, bool)>> = if st.get("error").is_some() { None } else if r.get("trade_type").is_some_and(|t| t == "hedged_kimp") {
            role(if st.get("deposit_amount").is_some() { "transit" } else { "spot" }).zip(role("hedge")).map(|(a, b)| vec![(a, true), (b, false)])
        } else {
            role("main").or(by.first().filter(|_| eq || by.len() == 1)).and_then(|l| {
                let s = side(&st, "direction", "side");
                if s == "?" && l["market"] == "perp" { return None }      // spot and stocks have no short
                Some(vec![(l, s != "short")])
            })
        };
        let Some((parts, usd)) = parts.zip(r["size_usd"].as_f64()) else { n += 1; lost += r["size_usd"].as_f64().unwrap_or(0.0); continue };
        for (l, long) in &parts {
            let b = sum.entry(place(l, sym)).or_default();
            b[!*long as usize] += usd;
            b[2] += 1.0;
            b[3] += (parts.len() - 1) as f64;
        }
    }
    json!({"buckets": sum.iter().map(|((a, c), b)| json!({"asset_class": a, "currency": c, "long_usd": round(b[0], 2), "short_usd": round(b[1], 2), "net_usd": round(b[0] - b[1], 2), "n": b[2] as i64, "hedge_n": b[3] as i64})).collect::<Vec<_>>(),
        "unknown": {"n": n, "size_usd": round(lost, 2)}, "basis": "entry_notional_usd"})
}

/// Equity measured per day → metrics. s = [(time in s, equity)], oldest first.
pub fn curve_metrics(s: &[(f64, f64)]) -> Value {
    let (Some(a), Some(z), true) = (s.first(), s.last(), s.len() > 1) else { return json!({"days": s.len(), "total_return_pct": null, "max_drawdown_pct": null, "sharpe": null, "sortino": null, "cagr_pct": null}) };
    let years = ((z.0 - a.0) / 86_400.0).floor().max(1.0) / 365.0;
    let total = z.1 / a.1 - 1.0;
    let (mut top, mut dd) = (a.1, 0.0f64);
    for (_, v) in s { top = top.max(*v); dd = dd.min(v / top - 1.0) }
    let r: Vec<f64> = s.windows(2).map(|w| w[1].1 / w[0].1 - 1.0).collect();
    let (n, per_year) = (r.len() as f64, (r.len() as f64 / years).sqrt());
    let mean = r.iter().sum::<f64>() / n;
    let ratio = |sd: f64| if r.len() > 1 && sd >= 1e-12 { round(mean / sd * per_year, 2) } else { 0.0 };
    json!({"days": s.len(), "total_return_pct": round(total * 100.0, 2), "max_drawdown_pct": round(dd * 100.0, 2), "sharpe": ratio((r.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt()),
        "sortino": ratio((r.iter().filter(|x| **x < 0.0).map(|x| x * x).sum::<f64>() / n).sqrt()), "cagr_pct": (years >= 0.25).then(|| round(((1.0 + total).powf(1.0 / years) - 1.0) * 100.0, 2))})      // a record shorter than three months stretched to a year would overstate
}

/// One trade row of the ledger → a trade on the screen.
pub fn trade(r: &Map<String, Value>) -> Value {
    let (m, size, pnl) = (meta(&r["metadata"]), r["size_usd"].as_f64(), r["pnl_usd"].as_f64());
    json!({"engine": r["engine"], "symbol": r["symbol"], "opened_at": crate::ledger::at_z(&r["opened_at"]), "closed_at": crate::ledger::at_z(&r["closed_at"]), "side": side(&m, "direction", "side"), "size_usd": size, "pnl_usd": pnl, "pnl_pct": pnl.zip(size.filter(|s| *s != 0.0)).map(|(p, s)| round(p / s * 100.0, 2)),
        "entry_price": m["entry_price"], "exit_price": m["exit_price"], "reason": first(&m, &["exit_reason", "reason"])})
}
/// One holding row of the ledger → a holding on the screen.
pub fn position(r: &Map<String, Value>) -> Value {
    let m = meta(&r["engine_state"]);
    let mut p = json!({"engine": r["engine"], "position_id": r["position_id"], "symbol": r["symbol"], "opened_at": crate::ledger::at_z(&r["opened_at"]), "side": side(&m, "direction", "side"), "size_usd": r["size_usd"], "entry_price": m["entry_price"], "sl_price": first(&m, &["stop", "sl", "sl_price"]), "tp_price": first(&m, &["tp", "tp_price"])});
    if let Some(e) = m.get("error") { p["error"] = e.clone() }
    p
}
