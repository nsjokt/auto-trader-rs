//! The table of corrected daily bars (config/corrected_bars.txt, M108.4): laid over the parsed answer of any stock market before the daily file, the store and the check of closed days see it, so all of them hold the same bar.
//! An entry works only while the source is wrong in the way that was looked at. A line that cannot be read makes the whole table an error: a skipped line would store the wrong bar for good.
use crate::{calendar::{day, iso}, equity::{Daily, Day}, gate, venue};
use at_runtime::data::Res;
use std::collections::BTreeMap;
use std::path::Path;

/// Prices (open, high, low, close) and volume as traded on that day. was = what the source gave, None = no bar.
#[derive(Clone, Debug)]
pub struct Entry { pub day: i64, pub px: [f64; 4], pub volume: i64, pub was: Option<[f64; 4]>, pub source: String }
/// inst_id → its entries, in order of days.
pub type Table = BTreeMap<String, Vec<Entry>>;

pub fn read(p: &Path) -> Res<Table> { std::fs::read_to_string(p).map_err(|e| e.to_string()).and_then(|t| parse(&t)).map_err(|e| format!("{}: {e}", p.display())) }

pub fn parse(text: &str) -> Res<Table> {
    let mut out = Table::new();
    for (n, l) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty() && !l.starts_with('#')) { entry(l, &mut out).map_err(|e| format!("line {}: {e} — {l}", n + 1))? }
    if out.is_empty() { return Err("no corrected bar at all (the file may be cut off)".into()) }
    Ok(out)
}

fn entry(l: &str, out: &mut Table) -> Res<()> {
    let [key, bar, was, source] = l.split('|').map(str::trim).collect::<Vec<_>>()[..] else { return Err("not 4 columns".into()) };
    let (id, date) = key.split_once(' ').ok_or("not a symbol and a day")?;
    let market = venue::parse_id(id).and_then(|x| x.0.stocks()).ok_or("unknown stock symbol")?;
    let ymd: Vec<i64> = date.split('-').filter_map(|x| x.parse().ok()).collect();
    let d = match ymd[..] { [y, m, d] if (1970..2100).contains(&y) => day(y, m, d), _ => return Err("odd date".into()) };
    if iso(d) != date { return Err("odd date".into()) }
    if market.calendar().session(d).is_none() { return Err("not a session of the calendar".into()) }
    let num = |s: &str| s.split_whitespace().map(|x| x.parse::<f64>().map_err(|_| format!("not a number {x}"))).collect::<Res<Vec<_>>>();
    let [open, high, low, close, volume] = num(bar)?[..] else { return Err("not the 5 numbers open, high, low, close, volume".into()) };
    let px = [open, high, low, close];
    if let Some(why) = gate::malformed(px, volume) { return Err(why.into()) }
    if volume < 1.0 || volume.fract() != 0.0 { return Err("odd volume".into()) }
    let was = if was == "-" { None } else { let [o, h, l, c] = num(was)?[..] else { return Err("the original value is 4 prices or -".into()) }; Some([o, h, l, c]) };
    if was == Some(px) { return Err("the original and the corrected value are the same".into()) }
    if source.is_empty() { return Err("no source".into()) }
    let list = out.entry(id.into()).or_default();
    if list.last().is_some_and(|x| x.day >= d) { return Err("the days are out of order or one is there twice".into()) }
    list.push(Entry { day: d, px, volume: volume as i64, was, source: source.into() });
    Ok(())
}

/// The same price written by two sources: one of them rounds old prices to whole units of today's shares.
fn same(a: &[f64; 4], b: &[f64; 4]) -> bool { a.iter().zip(b).all(|(x, y)| (x / y - 1.0).abs() < 3e-5) }

/// Lays the entries of one instrument over its answer. Returned = the days a person has to look at.
pub fn lay(y: &mut Daily, list: &[Entry]) -> Vec<String> {
    let mut odd = vec![];
    for e in list {
        let i = y.days.partition_point(|d| d.day < e.day);
        let there = y.days.get(i).filter(|d| d.day == e.day);
        // outside the answer: a bar put behind a short answer would be stored, and the days between could never follow
        if there.is_none() && (i == 0 || i == y.days.len()) { continue }
        let k: f64 = y.splits.iter().filter(|s| s.0 > e.day).map(|s| s.1).product();
        let now = there.map(|d| [d.open, d.high, d.low, d.close].map(|x| x * k)).filter(|p| p.iter().any(|x| !x.is_nan()));
        let volume = (e.volume as f64 * k).round();
        if now.is_some_and(|p| same(&p, &e.px)) && there.and_then(|d| d.volume).is_some_and(|v| (v as f64 / volume - 1.0).abs() < 1e-3) { continue }      // the source has corrected itself
        let known = match (&now, &e.was) { (Some(a), Some(b)) => same(a, b), (None, None) => true, _ => false };
        // what the source gives now is a third value: the entry stays (its values were checked, the store holds them), a person looks
        if !known { odd.push(format!("{} the source now gives yet another value {} — the value of the table is used", iso(e.day), now.map_or("no bar".into(), |p| format!("{p:?}")))) }
        // dividends lower all closes before their day by one factor, so it is the same for every bar between two of them
        let ex = |a: i64, b: i64| y.dividends.iter().any(|x| a < x.0 && x.0 <= b);
        let factor = |d: &Day| Some(d.adj / d.close).filter(|f| f.is_finite() && *f > 0.0);
        let before = y.days[..i].iter().rev().take_while(|d| !ex(d.day, e.day)).find_map(factor);
        let after = || y.days[i + there.is_some() as usize..].iter().take_while(|d| !ex(e.day, d.day)).find_map(factor);
        let Some(f) = before.or_else(after) else { odd.push(format!("{} no neighbouring bar in the same dividend period, so the adjusted price is unknown — not corrected", iso(e.day))); continue };
        let [open, high, low, close] = e.px.map(|x| x / k);
        let new = Day { day: e.day, open, high, low, close, adj: close * f, volume: Some(volume as i64) };
        if there.is_some() { y.days[i] = new } else { y.days.insert(i, new) }
    }
    odd
}
