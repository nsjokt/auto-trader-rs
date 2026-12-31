//! The last settlement (trades of the operating engines run again over the past) → the backtest on the screen. Nothing is run again here.
use super::round;
use crate::ctx::stamp;
use at_runtime::data::{Candle, Res};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

pub type Row = Map<String, Value>;
/// A comma-separated table → {heading: text} per row. Knows commas, line breaks and doubled quotes ("") inside a cell.
pub fn csv(text: &str) -> Res<Vec<Row>> {
    let (mut rows, mut row, mut cell, mut quoted) = (vec![], vec![], String::new(), false);
    let mut it = text.chars().peekable();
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
    if !row.is_empty() { row.push(cell); rows.push(row) }
    let mut it = rows.into_iter();
    let head = it.next().unwrap_or_default();
    it.filter(|r| r.len() > 1 || !r[0].is_empty()).enumerate().map(|(i, r)| if r.len() == head.len() { Ok(head.iter().cloned().zip(r.into_iter().map(Value::String)).collect()) } else { Err(format!("line {} of the settled trades is broken", i + 2)) }).collect()
}
fn s<'a>(r: &'a Row, k: &str) -> &'a str { r.get(k).and_then(Value::as_str).unwrap_or("") }
fn f(r: &Row, k: &str) -> Option<f64> { s(r, k).parse().ok().filter(|v: &f64| v.is_finite()) }
/// To the second, UTC. Some times in the ledger have decimals.
fn at(r: &Row, k: &str) -> String { s(r, k).chars().take(19).collect::<String>().replace(' ', "T") }
fn secs(t: &str) -> Res<f64> { Ok(at_runtime::replay::parse_iso(&if t.len() == 10 { format!("{t}T00:00:00") } else { t.into() })? as f64 / 1e6) }

/// Running profit, drawdown, months and trades of one engine. null without trades.
pub fn detail(rows: &[Row], engine: &str) -> Res<Value> {
    let mut t: Vec<&Row> = rows.iter().filter(|r| s(r, "engine") == engine).collect();
    if t.is_empty() { return Ok(Value::Null) }
    t.sort_by(|a, b| s(a, "closed_at").cmp(s(b, "closed_at")));
    let (mut sum, mut top, mut low, mut low_at, mut curve, mut months) = (0.0, 0.0f64, 0.0, 0, vec![], Map::new());
    for r in &t {
        let (p, day) = (f(r, "pnl_usd").ok_or("a settled trade has no P&L")?, at(r, "closed_at"));
        sum += p;
        top = top.max(sum);
        if sum - top < low { low = sum - top; low_at = curve.len() }
        let m = months.entry(&day[..day.len().min(7)]).or_insert(json!(0.0));
        *m = json!(round(m.as_f64().unwrap_or(0.0) + p, 2));
        curve.push(json!({"t": day, "v": round(sum, 2), "dd": round(sum - top, 2)}));
    }
    // With many points, thin them out evenly but keep the end and the deepest drawdown
    let (step, end) = (curve.len().div_ceil(400), curve.len() - 1);
    let curve: Vec<Value> = curve.into_iter().enumerate().filter(|(i, _)| i % step == 0 || *i == end || *i == low_at).map(|x| x.1).collect();
    Ok(json!({"n": t.len(), "pnl_usd": round(sum, 2), "max_dd_usd": round(low, 2), "curve": curve, "monthly": months,
        "trades": t.iter().rev().map(|r| json!({"opened_at": at(r, "opened_at"), "closed_at": at(r, "closed_at"), "symbol": s(r, "symbol"), "side": s(r, "side"), "pnl_usd": round(f(r, "pnl_usd").unwrap_or(0.0), 2), "reason": s(r, "exit_reason")})).collect::<Vec<_>>()}))
}

/// That engine's row of the settlement summary.
pub fn row(snap: &Value, engine: &str) -> Value {
    let hit = snap["engines"].as_array().into_iter().flatten().find(|e| e["engine"] == engine).or_else(|| snap["equity"].as_object()?.iter().find(|(k, _)| engine.starts_with(k.as_str())).map(|x| x.1));
    hit.map_or(Value::Null, |r| { let mut r = r.clone(); r["date"] = snap["date"].clone(); r })
}

/// The engine name for that strategy and symbol. When one symbol runs on two settings, the shorter name (the default setting).
pub fn engine<'a>(rows: &'a [Row], strategy: &str, coin: &str) -> Res<&'a str> {
    rows.iter().filter(|r| s(r, "symbol") == coin).map(|r| s(r, "engine")).filter(|e| !e.ends_with("_rebalance") && crate::strategy::of(e).is_some_and(|p| p.id == strategy)).min_by_key(|e| (e.len(), *e))
        .ok_or_else(|| format!("{strategy} {coin}: no trades in the settlement (the backtest covers only strategies and symbols in operation, without stock strategies that have no P&L per trade)"))
}

const MAX_BARS: usize = 2500;      // more bars than this at once freeze the browser — group a few into one
/// The backtest laid over the chart: trades, equity curve, results, bars, and what the same period is compared with. apr = interest rate of a deposit.
pub fn replay(rows: &[Row], snap: &Value, engine: &str, coin: &str, bars: Option<&[Candle]>, apr: f64) -> Res<Value> {
    let seed = row(snap, engine)["seed_usd"].as_f64().filter(|v| *v > 0.0).ok_or(format!("{engine}: the settlement has no starting capital"))?;
    let mine: Vec<&Row> = rows.iter().filter(|r| s(r, "engine") == engine).collect();
    let coins = mine.iter().map(|r| s(r, "symbol")).collect::<BTreeSet<_>>().len();
    let mut t = mine.into_iter().filter(|r| s(r, "symbol") == coin).map(|r| Ok((secs(&at(r, "closed_at"))?, f(r, "pnl_usd").ok_or("a settled trade has no P&L")?, secs(&at(r, "opened_at"))?, r))).collect::<Res<Vec<_>>>()?;
    t.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));      // of those closed at the same time, losses first
    let mut cap = seed;
    let mut curve = vec![(t.iter().map(|x| x.2).min_by(f64::total_cmp).ok_or("no trades")?, seed)];
    for x in &t { cap += x.1; curve.push((x.0, cap)) }
    // The yearly return uses the same period as the settlement table (first trade ~ end of the settlement)
    if let Some(end) = snap["crypto"]["end"].as_str().map(secs).transpose()?.filter(|e| *e > curve[curve.len() - 1].0) { curve.push((end, cap)) }
    let (from, to) = (curve[0].0, curve[curve.len() - 1].0);
    let m = at_core::perf::from_run(&curve.iter().map(|x| (x.0 as i64, x.1)).collect::<Vec<_>>(), &t.iter().map(|x| Some(x.1)).collect::<Vec<_>>(), seed, cap).ok().flatten();      // the only error: the period is too short to be stretched to a year → the results stay empty
    // Stretching trades of less than a year to a year would turn one −15 % into '−100 % a year'
    let yearly = |v: f64, d: usize| m.as_ref().filter(|m| m.years >= 1.0).map(|_| round(v, d));
    let stats = m.as_ref().map_or(json!({"n": t.len()}), |m| json!({"cagr": yearly(m.cagr, 1), "cum": round(m.cum_return, 1), "mdd": round(m.mdd, 1), "calmar": yearly(m.calmar, 3), "sharpe": yearly(m.sharpe, 2), "sortino": yearly(m.sortino, 2), "wr": round(m.win_rate, 1), "n": m.n_trades}));
    let mut out = json!({"engine": engine, "source": snap["date"], "interval": crate::strategy::tf(engine), "initial": seed, "final_capital": cap, "seed_coins": coins, "years": m.as_ref().map(|m| round(m.years, 1)), "stats": stats, "bench": null, "candles": null, "candles_step": 1,
        "equity": curve.iter().map(|x| json!({"t": stamp(x.0), "equity": x.1})).collect::<Vec<_>>(),
        "trades": t.iter().map(|(_, pnl, _, r)| { let m = crate::ledger::meta(&json!(s(r, "metadata"))); json!({"entry_time": at(r, "opened_at"), "exit_time": at(r, "closed_at"), "entry_price": m["entry_price"], "exit_price": m["exit_price"], "pnl_usd": pnl, "pnl_pct": f(r, "pnl_pct"), "is_winner": *pnl > 0.0, "direction": s(r, "side")}) }).collect::<Vec<_>>()});
    if t.iter().any(|x| crate::ledger::meta(&json!(s(x.3, "metadata"))).get("error").is_some()) { out["trades_error"] = json!("some trades have an unreadable price record") }
    let Some(b) = bars.filter(|b| !b.is_empty()) else { return Ok(out) };
    let step = (b.len() / MAX_BARS).max(1);
    out["candles_step"] = json!(step);
    out["candles"] = b.chunks(step).map(|g| json!({"t": stamp(g[0].t), "o": g[0].open, "h": g.iter().map(|x| x.high).fold(f64::MIN, f64::max), "l": g.iter().map(|x| x.low).fold(f64::MAX, f64::min), "c": g[g.len() - 1].close, "v": g.iter().map(|x| x.volume).sum::<f64>()})).collect();
    out["bench"] = bench(&b.iter().filter(|x| (from..=to).contains(&x.t)).map(|x| (x.t, x.close)).collect::<Vec<_>>(), apr);
    if crate::strategy::of(engine).is_some_and(|p| p.hedge()) && !out["bench"].is_null() { out["bench"]["hold"] = Value::Null }      // a strategy that buys the price difference of two markets is not compared with holding
    Ok(out)
}

/// Simply holding, and a deposit, over the same period. null under two days.
pub fn bench(c: &[(f64, f64)], apr: f64) -> Value {
    let (Some(a), Some(z)) = (c.first(), c.last()) else { return Value::Null };
    let years = (z.0 - a.0) / 86_400.0 / 365.25;
    if years * 365.25 < 2.0 { return Value::Null }
    let (mut top, mut dd) = (0.0f64, 0.0f64);
    for x in c { top = top.max(x.1); dd = dd.min(x.1 / top - 1.0) }
    let grown = |g: f64| (round((g - 1.0) * 100.0, 1), round((g.powf(1.0 / years) - 1.0) * 100.0, 1));
    let (hold, cash) = (grown(z.1 / a.1), grown((1.0 + apr).powf(years)));
    json!({"years": round(years, 1), "hold": {"total_pct": hold.0, "cagr_pct": hold.1, "mdd_pct": round(dd * 100.0, 1)}, "cash": {"total_pct": cash.0, "cagr_pct": cash.1, "apr_pct": round(apr * 100.0, 2)}})
}
