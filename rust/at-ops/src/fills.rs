//! What a fill on paper costs against the market: the price of the trade beside the open of the minute it was filled in. An order that goes out within that minute of its bar's close is held beside that close; what the price did before an order that came later is not in here (review of 2027-01-02).
//! Measures only. To hold beside it: `at-lab judge` starts at 0.30% for a round trip.
use crate::Res;
use at_data::venue::{parse_id, Place, Span};
use serde_json::Value;
use std::collections::BTreeMap;

const MIN: i64 = 60_000;

/// One closed trade in % of its size, a cost is positive: entry, exit, fees with funding.
pub struct Cost { pub engine: String, pub reason: String, pub entry: f64, pub exit: f64, pub fees: f64 }
impl Cost { fn all(&self) -> f64 { self.entry + self.exit + self.fees } }

/// The market and coin a trade of this engine was filled on, from its spec. None = two legs or stocks: no single minute to hold it beside.
pub fn place<'a>(spec: &'a Value, coin: &str) -> Option<(Place, &'a str)> { parse_id(spec["insts"].get(coin).or(spec["insts"].get("chart"))?["id"].as_str()?).filter(|(_, c)| *c == coin) }

pub fn cost(engine: &str, t: &Value, open: &mut dyn FnMut(i64) -> Res<f64>) -> Res<Cost> {
    let n = |k: &str| t[k].as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{engine}: a trade without {k}"));
    let mut at = |k: &str| { let s = t[k].as_str().ok_or_else(|| format!("{engine}: a trade without {k}"))?; open(at_runtime::replay::parse_iso(s.trim_end_matches('Z'))? / 1000 / MIN * MIN) };
    let side = match t["side"].as_str() { Some("long") => 1.0, Some("short") => -1.0, x => return Err(format!("{engine}: a trade with the side {x:?}")) };
    let (a, b, size) = (n("entry_price")?, n("exit_price")?, n("size_usd")?);
    if !(a > 0.0 && b > 0.0 && size > 0.0) { return Err(format!("{engine}: a trade with a price or size of 0")) }
    Ok(Cost { engine: engine.into(), reason: t["reason"].as_str().unwrap_or("-").into(), entry: side * (a / at("opened_at")? - 1.0) * 100.0, exit: -side * (b / at("closed_at")? - 1.0) * 100.0, fees: (side * (b / a - 1.0) - n("pnl_usd")? / size) * 100.0 })
}

/// The open of one minute, asked at the exchange itself. An answer with another minute or without a price is an error.
pub fn minute(p: Place, coin: &str, t: i64, now_ms: i64) -> Res<f64> {
    let x = p.exchange().ok_or("no exchange")?;
    let url = x.bars_url(coin, "1m", Span { since: t, step: MIN, left: (now_ms - t) / MIN, n: 2 })?;
    let v = serde_json::from_str(&crate::run(std::process::Command::new("curl").args(["-sSf", "-m", "20", &url]))?).map_err(|e| format!("{coin}: {e}"))?;
    crate::nap(0.15);
    x.read_bars(&v, false, now_ms)?.iter().find(|r| r.open_time == t).map(|r| r.open).filter(|o| o.is_finite() && *o > 0.0).ok_or_else(|| format!("{coin}: the exchange has no bar of {}", at_data::calendar::iso(t.div_euclid(86_400_000))))
}

fn middle(l: &[f64]) -> (f64, f64, f64) {
    let mut s = l.to_vec();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    ((s[(n - 1) / 2] + s[n / 2]) / 2.0, s.iter().sum::<f64>() / n as f64, s[n - 1])
}
/// By engine and by reason of the exit, and all together: median, mean and worst.
pub fn table(l: &[Cost]) -> Vec<String> {
    let mut by: BTreeMap<String, Vec<&Cost>> = BTreeMap::new();
    for c in l { for k in [format!("1 {}", c.engine), format!("2 exit by {}", c.reason), "3 all".into()] { by.entry(k).or_default().push(c) } }
    by.iter().map(|(k, l)| {
        let f = |g: fn(&Cost) -> f64| { let (m, a, w) = middle(&l.iter().map(|c| g(c)).collect::<Vec<_>>()); format!("{m:+.3} {a:+.3} {w:+.3}") };
        format!("{:<36} {:>4}   {}   {}   {}   {}", &k[2..], l.len(), f(|c| c.entry), f(|c| c.exit), f(|c| c.fees), f(Cost::all))
    }).collect()
}
pub const HEAD: &str = "% of the size: median mean worst     trades  entry                   exit                    fees and funding        round trip";
