//! Calculations of the board panels. The caller reads bars, ledger and state files and passes them in, and adds as_of too. Err = the reason to show in that panel.
use super::round;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// (start ms, close) of closed bars, oldest first.
pub type Closes = [(i64, f64)];

const ER_TREND: f64 = 0.18;      // the same value as an engine's daily regime threshold (display only — the engine judges on its own)

/// Log returns between consecutive bars: bar start → value.
fn rets(b: &Closes, step: i64) -> BTreeMap<i64, f64> {
    b.windows(2).filter(|w| w[1].0 - w[0].0 == step && w[0].1 > 0.0 && w[1].1 > 0.0).map(|w| (w[1].0, (w[1].1 / w[0].1).ln())).collect()
}

/// Pearson correlation. 0 when one side did not move.
fn cor(p: &[(f64, f64)]) -> f64 {
    let n = p.len() as f64;
    let (m, k) = (p.iter().map(|x| x.0).sum::<f64>() / n, p.iter().map(|x| x.1).sum::<f64>() / n);
    let s = |f: fn(f64, f64) -> f64| p.iter().map(|x| f(x.0 - m, x.1 - k)).sum::<f64>();
    let d = (s(|a, _| a * a) * s(|_, b| b * b)).sqrt();
    if d > 0.0 { s(|a, b| a * b) / d } else { 0.0 }
}

/// Correlation of the 1-minute moves of Bitcoin and Ether, shifted by k minutes. k > 0 = Bitcoin moves k minutes first.
pub fn leadlag(btc: &Closes, eth: &Closes) -> Value {
    let (x, y) = (rets(btc, 60_000), rets(eth, 60_000));
    let lags: Vec<Value> = (-5..=5).map(|k: i64| {
        let p: Vec<_> = x.iter().filter_map(|(t, v)| Some((*v, *y.get(&(t + k * 60_000))?))).collect();
        json!([k, (p.len() >= 60).then(|| round(cor(&p), 3))])
    }).collect();
    let n = x.keys().filter(|t| y.contains_key(t)).count();
    json!({"lags": lags, "n": n, "need": (n < 60).then_some(60)})
}

/// How many % an hour moved on average, by hour in Korean time (1h bars).
pub fn hours(b: &Closes) -> Result<Value, String> {
    let r = rets(b, 3_600_000);
    if r.len() < 48 { return Err("collecting 1-hour bars".into()) }
    let mut by = vec![(0.0, 0); 24];
    for (t, v) in &r {
        let h = &mut by[((t / 3_600_000 + 9) % 24) as usize];
        *h = (h.0 + v.abs() * 100.0, h.1 + 1);
    }
    Ok(json!({"hours": by.iter().map(|(s, n)| (*n > 0).then(|| round(s / *n as f64, 3))).collect::<Vec<_>>(), "n": r.len()}))
}

/// Correlation table of daily returns. Only days that every symbol has.
pub fn corr(coins: &[(&str, &Closes)]) -> Result<Value, String> {
    let s: Vec<BTreeMap<i64, f64>> = coins.iter().map(|c| c.1.iter().copied().collect()).collect();
    let days: Vec<i64> = s.first().into_iter().flat_map(|a| a.keys()).filter(|d| s.iter().all(|c| c.contains_key(d))).copied().collect();
    if days.len() < 20 { return Err(format!("only {} common daily bars", days.len())) }
    if s.iter().any(|c| c.values().any(|p| *p <= 0.0)) { return Err("there is a close of 0 or less".into()) }
    let r: Vec<Vec<f64>> = s.iter().map(|c| days.windows(2).map(|d| (c[&d[1]] / c[&d[0]]).ln()).collect()).collect();
    let m: Vec<Vec<f64>> = r.iter().map(|a| r.iter().map(|b| round(cor(&a.iter().copied().zip(b.iter().copied()).collect::<Vec<_>>()), 2)).collect()).collect();
    Ok(json!({"coins": coins.iter().map(|c| c.0).collect::<Vec<_>>(), "days": days.len() - 1, "m": m}))
}

/// The part of the distance moved that went in one direction (0–1).
fn efficiency(w: &[f64]) -> f64 {
    let path: f64 = w.windows(2).map(|x| (x[1] - x[0]).abs()).sum();
    if path > 0.0 { (w[w.len() - 1] - w[0]).abs() / path } else { 0.0 }
}

/// Regime of the last 90 days: when the 20-day efficiency is over the threshold 1 (up) or −1 (down), otherwise 0 (sideways).
pub fn regime(b: &Closes) -> Result<Value, String> {
    let c: Vec<f64> = b.iter().map(|x| x.1).collect();
    if c.len() < 21 { return Err(format!("only {} daily bars", c.len())) }
    let days: Vec<Value> = (20.max(c.len().saturating_sub(90))..c.len()).map(|i| {
        let er = efficiency(&c[i - 20..=i]);
        json!([b[i].0, c[i], round(er, 2), if er <= ER_TREND { 0 } else if c[i] > c[i - 20] { 1 } else { -1 }])
    }).collect();
    Ok(json!({"days": days, "threshold": ER_TREND}))
}

/// How many standard deviations the last value is from the mean of the window (deviation divided by n).
fn zscore(w: &[f64]) -> f64 {
    let last = w[w.len() - 1];
    if w.iter().all(|x| *x == last) { return 0.0 }      // dividing by the leftovers of a rounded mean would give ±1
    let m = w.iter().sum::<f64>() / w.len() as f64;
    (last - m) / (w.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / w.len() as f64).sqrt()
}

/// How often the next day rose, by how many standard deviations the close was from its 20-day mean. Past statistics, not a prediction model.
pub fn upprob(b: &Closes) -> Result<Value, String> {
    let c: Vec<f64> = b.iter().map(|x| x.1).collect();
    if c.len() < 20 { return Err(format!("only {} daily bars", c.len())) }
    let z: Vec<f64> = c.windows(20).map(zscore).collect();      // z[i] belongs to c[i + 19]
    const EDGES: [f64; 9] = [-2.0, -1.5, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5, 2.0];
    let bin = |v: f64| EDGES.iter().filter(|e| v >= **e).count();
    let mut n = [(0, 0); 10];
    for (v, d) in z.iter().zip(c[19..].windows(2)) {
        let h = &mut n[bin(*v)];
        *h = (h.0 + 1, h.1 + (d[1] > d[0]) as i32);
    }
    let up = |k: usize| (n[k].0 > 0).then(|| round(n[k].1 as f64 / n[k].0 as f64 * 100.0, 1));
    let bins: Vec<Value> = (0..10usize).map(|k| json!({"lo": k.checked_sub(1).map(|i| EDGES[i]), "hi": EDGES.get(k), "n": n[k].0, "up": up(k)})).collect();
    let now = z[z.len() - 1];
    Ok(json!({"z": round(now, 2), "bin": bin(now), "bins": bins, "days": z.len(), "up": up(bin(now))}))
}

/// Realized paper profit (in order of closing), and pairs with the backtest run again on the same money. trades = (time closed, profit). parity = results of the parity watch (engine → {items}).
pub fn pnl(trades: &[(String, f64)], parity: &Value) -> Value {
    let (mut s, mut peak, mut dd) = (0.0f64, 0.0f64, 0.0f64);      // added up from values before rounding
    for (_, v) in trades { s += v; peak = peak.max(s); dd = dd.min(s - peak) }
    let mut pairs: Vec<Value> = vec![];
    for (eng, d) in parity.as_object().into_iter().flatten() {
        for i in d["items"].as_array().into_iter().flatten().filter(|i| i["kind"] == "match") {
            let (a, r) = (&i["paper"], &i["replay"]);
            let (Some(at), Some(p), Some(q)) = (a["closed_at"].as_str().filter(|x| !x.is_empty()), a["pnl_usd"].as_f64(), r["pnl_usd"].as_f64()) else { continue };
            let (Some(size), Some(base)) = (a["size_usd"].as_f64().filter(|x| *x != 0.0), r["size_usd"].as_f64().filter(|x| *x != 0.0)) else { continue };
            pairs.push(json!({"engine": eng, "symbol": i["symbol"], "at": at, "paper": round(p, 2), "replay": round(q / base * size, 2)}));      // the run-again side enters with slightly other amounts → return × the real amount
        }
    }
    pairs.sort_by(|a, b| a["at"].as_str().cmp(&b["at"].as_str()));
    let t: Vec<Value> = trades.iter().map(|(at, v)| json!([format!("{at}Z"), round(*v, 2)])).collect();
    json!({"since": "2026-11-21T00:00:00Z", "trades": t, "total": round(s, 2), "max_dd": round(dd, 2), "pairs": pairs})
}

/// The fan made from the profits of past trades. With fewer than 20 trades it says nothing.
pub fn montecarlo(v: &[f64]) -> Value {
    if v.len() < 20 { json!({"n": v.len(), "need": 20}) } else { simulate(v, 1000, 1) }
}

/// What the same number of further trades would give, drawn at random from the past ones (fixed seed = the same picture after a refresh).
pub fn simulate(v: &[f64], paths: usize, seed: u64) -> Value {
    let (mut x, n) = (seed, v.len());
    let mut pick = || {      // splitmix64
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        v[((z ^ (z >> 31)) % n as u64) as usize]
    };
    let all: Vec<Vec<f64>> = (0..paths).map(|_| { let mut s = 0.0; std::iter::once(0.0).chain((0..n).map(|_| { s += pick(); s })).collect() }).collect();
    let steps: Vec<Vec<f64>> = (0..=n).map(|i| { let mut c: Vec<f64> = all.iter().map(|p| p[i]).collect(); c.sort_by(f64::total_cmp); c }).collect();
    let band = |q: f64| steps.iter().map(|c| round(c[(q * (paths - 1) as f64) as usize], 1)).collect::<Vec<_>>();
    json!({"n": n, "paths": paths, "lo": band(0.05), "mid": band(0.5), "hi": band(0.95), "some": all[..paths.min(40)].iter().map(|p| p.iter().map(|x| round(*x, 1)).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "loss_pct": round(steps[n].iter().filter(|x| **x < 0.0).count() as f64 / paths as f64 * 100.0, 1)})
}

/// One symbol of the quotes panel: price now, % against the last closed daily bar, a small line.
pub fn quote(daily: &Closes, px: f64) -> Result<Value, String> {
    let last = daily.last().filter(|x| x.1 > 0.0).ok_or("no daily bars")?.1;
    Ok(json!({"px": px, "chg": round((px / last - 1.0) * 100.0, 2), "line": daily.iter().map(|x| x.1).chain([px]).collect::<Vec<_>>()}))
}

/// The values one strategy compared in its last decision (`why` of the state file), grouped by symbol, only the four that meet most conditions. (number of symbols, rows)
pub fn why(conds: &Value) -> (usize, Vec<Value>) {
    let mut who: Vec<(&Value, Vec<&Value>)> = vec![];
    for c in conds.as_array().into_iter().flatten() {
        match who.iter_mut().find(|w| w.0 == &c["who"]) { Some(w) => w.1.push(c), None => who.push((&c["who"], vec![c])) }
    }
    let mut rows: Vec<(usize, usize, Value)> = who.iter().map(|(k, v)| {
        let met = [1, -1].map(|s| v.iter().filter(|c| c["side"] == s || c["side"] == 2).count()).into_iter().max().unwrap_or(0);      // side 2 = fits either side
        let conds: Vec<Value> = v.iter().map(|c| json!({"what": c["what"], "v": c["v"], "line": c["line"], "side": c["side"]})).collect();
        (met, v.len(), json!({"who": k, "met": met, "n": v.len(), "conds": conds}))
    }).collect();
    rows.sort_by(|a, b| (b.0 * a.1).cmp(&(a.0 * b.1)).then(b.0.cmp(&a.0)));      // the share met; when equal, the number met
    (rows.len(), rows.into_iter().take(4).map(|r| r.2).collect())
}

/// One stock paper wallet. state = the state file (Null when there is none yet), or why it could not be read.
pub struct Wallet<'a> { pub label: &'a str, pub state: Result<Value, String> }

/// Holdings now: (symbol, amount bought, average price). Average price = only buys since everything was last sold.
fn held(state: &Value) -> Vec<(&String, Option<(f64, f64)>)> {
    let mut lots: BTreeMap<&str, (f64, f64)> = BTreeMap::new();      // symbol → (quantity, amount bought)
    for t in state["trades"].as_array().into_iter().flatten() {
        let (Some(tk), px, d) = (t["ticker"].as_str(), t["price"].as_f64().unwrap_or(0.0), t["delta_usd"].as_f64().unwrap_or(0.0)) else { continue };
        if px <= 0.0 { continue }
        let (q, cost) = lots.get(tk).copied().unwrap_or((0.0, 0.0));
        let left = q + d / px;
        // shortcut: less than 1 % left counts as all sold (because of rebalancing costs it is never exactly 0)
        lots.insert(tk, if d > 0.0 { (left, cost + d) } else if left <= q * 0.01 { (0.0, 0.0) } else { (left, cost * left / q) });
    }
    state["shares"].as_object().into_iter().flatten().filter_map(|(tk, n)| {
        let n = n.as_f64().filter(|n| *n != 0.0)?;
        let entry = lots.get(tk.as_str()).filter(|l| l.0 > 0.0).map(|l| round(l.1 / l.0, 4));
        Some((tk, entry.map(|e| (round(n * e, 2), e))))
    }).collect()
}

/// Open holdings (coin ledger + stock paper wallets) and their weights. For a wallet that could not be read the reason goes to unread and weights stay empty (left out in silence it would read as 'nothing held'). noted = the holding was read but there is no close, so the price paid is shown.
/// coin_usd = coin capital, coin = coin holdings [{symbol, engine, usd}], px = stock → last close, unread = why the list of wallets could not be read (if so).
pub fn positions(coin_usd: f64, coin: Vec<Value>, wallets: &[Wallet], px: &BTreeMap<String, Result<f64, String>>, mut unread: Vec<String>) -> Value {
    let (mut eq, mut noted, mut total) = (vec![], vec![], coin_usd);
    for w in wallets {
        let st = match &w.state { Ok(s) => s, Err(e) => { unread.push(format!("{} — {e}", w.label)); continue } };
        total += st["equity_curve"].as_array().and_then(|c| c.last()?[1].as_f64()).or(st["initial_capital"].as_f64()).unwrap_or(0.0);      // 0 = a strategy without a wallet yet
        let mut lost: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();      // reason → symbols
        for (tk, lot) in held(st) {
            let p = px.get(tk).map_or(Err("no close"), |p| p.as_ref().copied().map_err(String::as_str)).map_err(|e| lost.entry(e).or_default().insert(tk.as_str())).ok();      // the reason is in lost
            let pnl = p.zip(lot).map(|(p, (size, entry))| round(round((p / entry - 1.0) * 100.0, 2) / 100.0 * size, 2));      // an amount that matches the % shown beside it (two decimals)
            if lot.is_none() { unread.push(format!("{} — no record of buying {tk}", w.label)) }      // a holding of unknown size is not counted as $0
            eq.push(json!({"symbol": tk, "engine": w.label, "side": "long", "usd": lot.map(|l| round(l.0 + pnl.unwrap_or(0.0), 2)), "pnl": pnl}));
        }
        noted.extend(lost.into_iter().map(|(why, l)| format!("{} — {} {why} (written at the price paid)", w.label, l.into_iter().collect::<Vec<_>>().join(", "))));
    }
    let sum = |v: &[Value]| v.iter().filter_map(|p| p["usd"].as_f64()).sum::<f64>();
    let (es, cs) = (sum(&eq), sum(&coin));
    let pct = |x: f64| (total != 0.0 && unread.is_empty()).then(|| round(x / total * 100.0, 1));
    json!({"share": {"equity": pct(es), "coin": pct(cs), "cash": pct(total - es - cs)}, "equity": eq, "coin": coin, "unread": unread, "noted": noted})
}
