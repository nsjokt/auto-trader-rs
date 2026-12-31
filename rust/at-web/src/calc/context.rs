//! The context of one trade: the market at entry and exit (only daily bars closed before) and the prices passed while holding.
use super::round;
use crate::ledger::first;
use at_runtime::data::Candle;
use serde_json::{json, Map, Value};

const DAY: f64 = 86_400.0;
const STALE: f64 = 3.0 * DAY;
fn pct(a: f64, b: f64) -> f64 { round((a / b - 1.0) * 100.0, 3) }
fn mean(v: &[f64]) -> f64 { v.iter().sum::<f64>() / v.len() as f64 }
fn sd(v: &[f64]) -> f64 { let m = mean(v); (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (v.len() - 1) as f64).sqrt() }

/// Only from daily bars closed before `at`. Empty with fewer than 21 bars or when the data ended more than three days ago — an old value is not shown as the present one.
pub fn market(daily: &[Candle], at: f64) -> Map<String, Value> {
    let d = &daily[..daily.partition_point(|c| c.t + DAY <= at)];
    if d.len() < 21 || at - (d[d.len() - 1].t + DAY) > STALE { return Map::new() }
    let (n, last) = (d.len(), d[d.len() - 1].close);
    let c: Vec<f64> = d.iter().map(|x| x.close).collect();
    let sma = |k: usize| (n >= k).then(|| pct(last, mean(&c[n - k..])));
    let tr = d.iter().enumerate().skip(n - 14).map(|(i, x)| (x.high - x.low).max((x.high - c[i - 1]).abs()).max((x.low - c[i - 1]).abs())).sum::<f64>() / 14.0;
    let r: Vec<f64> = c[n.saturating_sub(31)..].windows(2).map(|w| w[1] / w[0] - 1.0).collect();
    // An exponential mean (1/14) that starts from the first difference
    let (mut up, mut dn) = ((c[1] - c[0]).max(0.0), (c[0] - c[1]).max(0.0));
    for w in c[1..].windows(2) { let x = w[1] - w[0]; up += (x.max(0.0) - up) / 14.0; dn += ((-x).max(0.0) - dn) / 14.0 }
    let v: Vec<f64> = d[n - 21..n - 1].iter().map(|x| x.volume).collect();
    let m = json!({"vs_sma20_pct": sma(20), "vs_sma50_pct": sma(50), "vs_sma200_pct": sma(200), "atr14_pct": round(tr / last * 100.0, 3), "rvol30_ann_pct": (n > 31).then(|| round(sd(&r) * 365f64.sqrt() * 100.0, 2)),
        "ret7_pct": pct(last, c[n - 8]), "ret30_pct": (n > 31).then(|| pct(last, c[n - 31])), "rsi14": round(if dn > 0.0 { 100.0 - 100.0 / (1.0 + up / dn) } else { 100.0 }, 2), "vol_z20": Some(sd(&v)).filter(|s| *s > 0.0).map(|s| round((d[n - 1].volume - mean(&v)) / s, 2)),
        "from_high20_pct": pct(last, d[n - 20..].iter().map(|x| x.high).fold(f64::MIN, f64::max)), "from_low20_pct": pct(last, d[n - 20..].iter().map(|x| x.low).fold(f64::MAX, f64::min))});
    m.as_object().cloned().unwrap_or_default()
}

fn half(tf: f64, (opened, closed): (f64, f64)) -> f64 { tf.min(closed - opened) / 2.0 }
fn held(bars: &[Candle], tf: f64, at: (f64, f64)) -> Vec<&Candle> { bars.iter().filter(|x| (x.t + tf).min(at.1) - x.t.max(at.0) >= half(tf, at)).collect() }
/// Are the bars there without a gap from the buy to the sale — with even one missing, high and low are wrong.
pub fn covers(bars: &[Candle], tf: f64, at: (f64, f64)) -> bool {
    let b = held(bars, tf, at);
    let (Some(a), Some(z)) = (b.first(), b.last()) else { return false };
    a.t - at.0 <= half(tf, at) && at.1 - (z.t + tf) <= half(tf, at) && ((z.t - a.t) / tf).round() as usize + 1 == b.len()
}

/// The best and worst value while holding, and how much was given back from the best. tf = seconds of a bar, side = +1 long · −1 short.
/// shortcut: a bar that overlaps the holding by more than half counts with its whole high and low, give 1m bars when it must be more exact
pub fn path(bars: &[Candle], tf: f64, at: (f64, f64), side: f64, entry: f64, exit: Option<f64>) -> Map<String, Value> {
    if !covers(bars, tf, at) { return Map::from_iter([("path_complete".into(), json!(false))]) }
    let b = held(bars, tf, at);
    let (hi, lo) = (b.iter().map(|x| x.high).fold(f64::MIN, f64::max), b.iter().map(|x| x.low).fold(f64::MAX, f64::min));
    let rel = |px: f64| (px / entry - 1.0) * 100.0 * side;
    let (best, worst) = if side > 0.0 { (rel(hi), rel(lo)) } else { (rel(lo), rel(hi)) };
    let real = exit.map(rel);
    let m = json!({"path_complete": true, "mfe_pct": round(best, 3), "mae_pct": round(worst, 3), "realized_pct": real.map(|r| round(r, 3)), "giveback_pct": real.filter(|_| best > 0.0).map(|r| round(best - r, 3))});
    m.as_object().cloned().unwrap_or_default()
}

/// md = metadata of the trade, daily = daily bars of the symbol, btc = daily bars of Bitcoin, bars and tf = the bars for prices while holding.
pub fn trade(md: &Value, (opened, closed): (f64, f64), daily: &[Candle], btc: &[Candle], bars: &[Candle], tf: f64) -> Value {
    let es = &md["entry_state"];
    let side = [&md["direction"], &md["side"], &es["direction"], &es["side"]].iter().find_map(|v| match v.as_str()?.to_lowercase().as_str() { "long" | "buy" => Some(1.0), "short" | "sell" => Some(-1.0), _ => None });
    let entry = [&md["entry_price"], &es["entry_price"]].iter().find_map(|v| v.as_f64().filter(|p| *p > 0.0));
    let fee: f64 = ["entry_fee_usd", "exit_fee_usd", "entry_fee", "exit_fee"].iter().filter_map(|k| md[*k].as_f64()).sum();
    let mut out = json!({"exit_reason": first(md, &["exit_reason", "reason"]), "weekday": ((opened / DAY).floor() as i64 + 3).rem_euclid(7), "hour_utc": (opened.rem_euclid(DAY) / 3600.0).floor() as i64, "funding_usd": md["funding_usd"], "gross_usd": md["gross_usd"],
        "fee_usd": (fee != 0.0).then(|| round(fee, 6)), "hold_hours": round((closed - opened) / 3600.0, 2)});
    for (head, m) in [("", market(daily, opened)), ("btc_", market(btc, opened)), ("exit_", market(daily, closed)), ("", side.zip(entry).map(|(s, e)| path(bars, tf, (opened, closed), s, e, md["exit_price"].as_f64())).unwrap_or_default())] {
        for (k, v) in m { out[format!("{head}{k}")] = v }
    }
    out
}
