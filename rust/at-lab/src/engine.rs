//! A cell of an operating strategy — decisions are exactly the replay of at_engines (spec → assembly → run). In a copy of the config only symbols and interval are changed to the cell's.
use crate::data::No;
use at_engines::registry::{find, strategies, Feed};
use at_engines::{build_replay, inputs};
use at_ops::settle::feed::minute_end;
use at_runtime::replay::{iso_naive, Driver};
use serde_json::{json, Value};
use std::path::Path;

/// A cell ready for replay. cap = sum of capital allotted to its engines, span = the time (s) over which bars, funding and 1m bars all exist.
pub struct Plan { pub specs: Vec<Value>, pub cap: f64, pub span: (f64, f64), pub print: Vec<String> }

pub fn known(id: &str) -> bool { find(id).is_some() }

/// Looks at one cell. now = seconds.
pub fn plan(cfg: &Value, data: &Path, id: &str, (venue, market, bases, tf): (&str, &str, &[&str], &str), now: f64) -> Result<Plan, No> {
    let st = find(id).ok_or_else(|| No::Bad(format!("{id}: unknown strategy")))?;
    let d = &st.decl;
    if d.legs.len() > 1 { return Err(No::NotFor("a strategy that holds two exchanges against each other — it cannot be split into cells".into())) }
    let (_, v, m) = d.legs[0];
    if (v, m) != (venue, market) { return Err(No::NotFor(format!("the operating engine does only {v}/{m}"))) }
    if d.aux() || st.feed.is_some_and(Feed::listings) { return Err(No::NotFor("the symbols come from notices or a stock list, not from a cell".into())) }
    if st.feed == Some(Feed::Perp) && data.join("m73").exists() { return Err(No::NotFor("the replay reads data/m73 (the 2026 sample not opened yet) — only with a data folder without m73".into())) }
    let mut cfg = cfg.clone();
    for d in strategies().iter().map(|s| &s.decl) { if d.id != id && cfg[d.id].is_object() { cfg[d.id]["enabled"] = json!(false) } }      // so that it is not held back by the end of another strategy's 1m bars
    cfg[id]["enabled"] = json!(true);
    (cfg[id][st.coins], cfg[id]["interval"]) = (json!(bases), json!(tf));
    for k in bases.iter().map(|b| format!("{id}_{}", b.to_lowercase())).filter(|_| st.per_coin) { if cfg["strategy_weights"][&k].as_f64().unwrap_or(0.0) == 0.0 { cfg["strategy_weights"][k] = json!(0.1) } }      // a symbol without a weight = 10 % (as in the old matrix)
    // Only a missing file is 'no data', the rest is a failure — neither counts as passed
    let no = |e: String| if e.contains("(os error 2)") { No::Missing(e) } else { No::Bad(e) };
    let specs = match inputs::replay(&cfg, data, id, 0.0, now, now).map_err(no)? { Value::Array(v) => v, one => vec![one] };
    let (engines, cx) = build_replay(&specs, data).map_err(no)?;
    let (mut a, mut z, mut print) = (f64::MIN, now, vec![]);
    for s in engines.iter().flat_map(|e| e.series()).filter(|s| bases.contains(&s.base.as_str())) {
        if s.tf != tf { return Err(No::NotFor(format!("the engine decides only on {} bars", s.tf))) }
        let (key, st) = (format!("{}/{}/{}/{}", s.venue, s.market, s.base, s.tf), cx.stores.get(&(s.id.clone(), s.tf.clone())));
        let bars = st.map_or(vec![], |b| b.candles((now * 1000.0) as i64, 1_000_000));
        let (Some(x), Some(y)) = (bars.first(), bars.last()) else { return Err(No::Missing(format!("the quote store has no bars {key}"))) };
        a = a.max(x.t_ms as f64 / 1000.0);
        z = z.min(y.t_ms as f64 / 1000.0 + st.map_or(0.0, |b| b.step as f64 / 1000.0));
        let text = format!("quote store {key} {} bars last {}", bars.len(), iso_naive(y.t_ms * 1000));
        if !print.contains(&text) { print.push(text) }
    }
    for f in cx.funding.values() { z = z.min(f.last().map_or(0.0, |x| (x.0 / 3_600_000 + 8) as f64 * 3600.0)) }
    if let Some(m) = minute_end(data, &cfg).map_err(no)? { z = z.min(m as f64 / 1e6); print.push(format!("1-minute bars end {}", iso_naive(m))) }
    let cap = specs.iter().map(|s| s["seed_usd"].as_f64()).sum::<Option<f64>>().ok_or_else(|| No::Bad("the spec has no starting capital".into()))?;
    Ok(Plan { specs, cap, span: (a, z), print })
}

/// Replays [start, end) → (trade rows of the ledger, number of holdings still open at the end). half = spread per side.
pub fn run(p: &Plan, data: &Path, half: f64, start: f64, end: f64) -> Result<(Vec<Value>, usize), String> {
    let mut specs = p.specs.clone();
    for s in &mut specs { s["half_spread"] = json!(half) }
    let (mut engines, mut cx) = build_replay(&specs, data)?;
    Driver::new(specs[0]["close_delay"].as_f64().ok_or("the spec has no close_delay")?).run(&mut engines, &mut cx, start, end)?;
    let gaps = cx.funding_gaps.borrow();
    if !gaps.is_empty() { return Err(format!("the funding data does not cover the holding (after it counted as 0): {:?}", gaps.keys())) }
    if let Some(b) = &cx.broken { return Err(format!("the replay broke off: {b}")) }
    drop(gaps);
    Ok((cx.trades, engines.iter().map(|e| e.open_rows().len()).sum()))
}
