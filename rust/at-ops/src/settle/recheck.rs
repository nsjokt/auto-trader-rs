//! The running strategies looked at again, from the trades of the last settlement: is there still something left per trade, lately, without the best trades, at a higher cost. Nothing is replayed.
use crate::Res;
use at_engines::spec::{days, read_json};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// (day of the exit, profit in % of the money put in)
pub type Back = (i64, f64);

/// Orders of a stock wallet → round trips: each symbol from nothing held to nothing held, costs taken off. What is still held does not count.
pub fn rounds(orders: &[Value]) -> Res<Vec<Back>> {
    let (mut held, mut out) = (BTreeMap::<&str, [f64; 3]>::new(), vec![]);      // symbol → money so far, bought for, shares
    for o in orders {
        let f = |k: &str| o[k].as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("an order has no {k}: {o}"));
        let s = |k: &str| o[k].as_str().ok_or_else(|| format!("an order has no {k}: {o}"));
        let (usd, price, buys) = (f("delta_usd")?.abs(), f("price")?, match s("side")? { "buy" => true, "sell" => false, x => return Err(format!("an order is neither buy nor sell: {x}")) });
        if price <= 0.0 { return Err(format!("an order without a price: {o}")) }
        let h = held.entry(s("ticker")?).or_default();
        if buys { *h = [h[0] - usd - f("cost_usd")?, h[1] + usd, h[2] + usd / price] } else { *h = [h[0] + usd - f("cost_usd")?, h[1], h[2] - usd / price] }
        if h[1] <= 0.0 { return Err(format!("sold before it was bought: {o}")) }
        // shares are rounded and split → what is left of a sale of everything is never exactly 0
        if !buys && h[2] * price < 0.05 * h[1] { out.push((days(s("date")?)?, h[0] / h[1] * 100.0)); held.remove(s("ticker")?); }
    }
    Ok(out)
}

/// One row: trades · mean % per trade · last two years · this year · without the best (one in ten, at most 10) · with 0.3% more cost. None = no trade there, which is not 0%.
pub fn row(t: &[Back], today: i64, new_year: i64) -> [(usize, Option<f64>); 5] {
    let mean = |v: &[f64]| (v.len(), (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64));
    let from = |d: i64| mean(&t.iter().filter(|x| x.0 >= d).map(|x| x.1).collect::<Vec<_>>());
    let mut v: Vec<f64> = t.iter().map(|x| x.1).collect();
    v.sort_by(f64::total_cmp);
    let all = mean(&v);
    let best = (v.len() as f64 * 0.1).round().clamp(1.0, 10.0) as usize;
    [all, from(today - 730), from(new_year), mean(&v[..v.len().saturating_sub(best)]), (all.0, all.1.map(|m| m - 0.3))]
}

pub fn table(cfg: &Value, raw: &Path, now: f64) -> Res<String> {
    let (coins, stocks) = super::strategies(cfg)?;
    let today = (now / 86_400.0) as i64;
    let new_year = days(&format!("{}-01-01", &super::today(now)[..4]))?;
    let mut out = format!("{:<18}{:>7}{:>9}{:>16}{:>16}{:>11}{:>9}\n", "mean % per trade", "trades", "all", "last 2 years", "this year", "no best", "+0.3%");
    for (k, stock) in coins.iter().map(|k| (*k, false)).chain(stocks.iter().map(|k| (*k, true))) {
        let d = read_json(&raw.join(if stock { format!("eq_{k}.json") } else { format!("{k}.json") }))?;
        let l = d["trades"].as_array().ok_or_else(|| format!("{k}: no trade list"))?;
        let t = if stock { rounds(l).map_err(|e| format!("{k}: {e}"))? } else {
            l.iter().map(|r| { let t = super::trade(r)?; if t.size > 0.0 { Ok((t.closed / super::DAY_US, t.pnl / t.size * 100.0)) } else { Err(format!("{k}: a trade without a size: {r}")) } }).collect::<Res<Vec<_>>>()?
        };
        let [a, b, c, e, f] = row(&t, today, new_year);
        let (p, n) = (|x: Option<f64>| x.map_or("–".into(), |x| format!("{x:+.2}")), |x: (usize, Option<f64>)| x.1.map_or("–".into(), |m| format!("{m:+.2} ({})", x.0)));
        out += &format!("{k:<18}{:>7}{:>9}{:>16}{:>16}{:>11}{:>9}\n", a.0, p(a.1), n(b), n(c), p(e.1), p(f.1));
    }
    Ok(out)
}
