//! Data that cannot be had again once it has passed (OKX settled funding = the last three months only, US intraday bars = 1m 7 days, 5m 59 days) and Yahoo's daily dollar/won that the replay reads — fetched every day and joined to the old files.
//! File names and columns are those of the old Python collectors (fetch_exchange_funding.py, us_intraday.py, fetch_fx_history.py). A missing file is not created — with a wrong folder mounted the history would split in two.
use crate::{venue::us as cal, door::{Ask, Door}, store::{parquet, put}};
use arrow_array::{ArrayRef, Float64Array, TimestampNanosecondArray};
use at_runtime::{data::{read_cols, Res}, direct::won};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const HOUR: i64 = 3_600_000;
/// How long a request may wait for its turn — nothing here is urgent, so it goes out slowly within half of our share
const WAIT_MS: i64 = 600_000;
const FUNDING: [&str; 8] = ["ETH", "SOL", "BTC", "XRP", "DOGE", "ADA", "AVAX", "LINK"];
/// The same 14 symbols as the LLM ledger of American stocks (4 ETFs + 10 large caps)
const STOCKS: [&str; 14] = ["SPY", "QQQ", "IWM", "TLT", "AAPL", "MSFT", "NVDA", "AMZN", "GOOGL", "META", "TSLA", "JPM", "XOM", "LLY"];
/// Interval, how many days Yahoo gives, bar length (ms)
const INTRADAY: [(&str, i64, i64); 3] = [("1m", 7, 60_000), ("5m", 59, 300_000), ("1h", 729, HOUR)];

type Rows = Vec<(i64, Vec<f64>)>;
/// Funding settles at least every 8 hours (our 8 symbols) — a wider gap means one is missing
const FUNDING_GAP: i64 = 9 * HOUR;
/// Go back only as far as OKX still gives (three months)
const FUNDING_BACK: i64 = 80 * cal::DAY_MS;
const OHLC: [&str; 5] = ["open", "high", "low", "close", "volume"];

/// Joins new rows to the old file (same time = the new value wins). Times in ms. Returns the number of rows in the file.
pub fn merge(p: &Path, t: &str, cols: &[&str], utc: bool, new: Rows) -> Res<usize> {
    let names: Vec<&str> = [t].into_iter().chain(cols.iter().copied()).collect();
    let mut old = read_cols(p, &names)?.into_iter();
    let at = old.next().ok_or("no column")?.i()?;
    let vals = old.map(|c| c.f()).collect::<Res<Vec<_>>>()?;
    let mut all: BTreeMap<i64, Vec<f64>> = at.iter().enumerate().map(|(i, t)| (*t, vals.iter().map(|v| v[i]).collect())).collect();
    all.extend(new.into_iter().map(|(t, v)| (t * 1_000_000, v)));
    let time = TimestampNanosecondArray::from_iter_values(all.keys().copied());
    let mut out: Vec<(&str, ArrayRef)> = vec![(t, if utc { Arc::new(time.with_timezone("UTC")) } else { Arc::new(time) })];
    for (k, c) in cols.iter().enumerate() { out.push((c, Arc::new(all.values().map(|v| Some(v[k]).filter(|x| x.is_finite())).collect::<Float64Array>()))) }
    put(p, &parquet(out)?)?;
    Ok(all.len())
}

/// Yahoo's bar answer → (time in s, [open, high, low, close, volume]). Rows without a close are left out.
fn chart(v: &Value, sym: &str, iv: &str) -> Res<Vec<(i64, Vec<f64>)>> {
    let r = &v["chart"]["result"][0];
    let same = r["meta"]["symbol"] == sym || (sym == "KRW=X" && r["meta"]["symbol"] == "USDKRW=X");      // Yahoo's two names for one rate; now and then it answers with the long one
    if !same || r["meta"]["dataGranularity"] != iv { return Err(format!("{sym} {iv}: another answer {} {}", r["meta"]["symbol"], v["chart"]["error"])) }
    let t = r["timestamp"].as_array().ok_or_else(|| format!("{sym} {iv}: empty answer"))?;
    let q = OHLC.map(|c| r["indicators"]["quote"][0][c].as_array().filter(|a| a.len() == t.len()));
    let [Some(o), Some(h), Some(l), Some(c), Some(w)] = q else { return Err(format!("{sym} {iv}: a column is missing or differs in length")) };
    let f = |x: &Value| x.as_f64().unwrap_or(f64::NAN);      // Yahoo gives null for a missing value — stored as empty
    (0..t.len()).filter(|i| f(&c[*i]) > 0.0).map(|i| Ok((t[i].as_i64().ok_or_else(|| format!("{sym} {iv}: odd time {}", t[i]))?, [o, h, l, c, w].iter().map(|a| f(&a[i])).collect()))).collect()
}
fn yahoo(d: &Door, sym: &str, iv: &str, days: i64, now: i64) -> Res<Vec<(i64, Vec<f64>)>> {
    let u = format!("https://query1.finance.yahoo.com/v8/finance/chart/{sym}?period1={}&period2={}&interval={iv}&includePrePost=false", now / 1000 - days * 86_400, now / 1000);
    d.ask(&[Ask::of(u)], WAIT_MS, |_, v| { let r = chart(&v, sym, iv); (r.as_ref().is_ok_and(|r| !r.is_empty()), r) }).pop().ok_or("not asked")?
}

/// Before fetching: without the file to extend nothing is asked.
fn there(p: PathBuf) -> Res<PathBuf> { if p.exists() { Ok(p) } else { Err(format!("{}: missing — the old file is needed to extend it (look at the link of the folder)", p.display())) } }

fn fx(d: &Door, data: &Path, now: i64) -> Res<()> {
    let p = there(data.join("fx/KRW_X_1d.parquet"))?;
    let rows: Rows = yahoo(d, "KRW=X", "1d", 5 * 365, now)?.into_iter().filter_map(|(t, mut v)| {
        let day = (t + if t % 86_400 == 82_800 { 3600 } else { 0 }).div_euclid(86_400);      // during London summer time the day's row comes stamped 23:00 UTC of the day before
        v.pop();
        ((day + 3).rem_euclid(7) < 5).then_some((day * cal::DAY_MS, v))      // on weekends Friday's value comes once more, stamped with the present time
    }).collect();
    if let Some(x) = rows.iter().find(|r| r.1.iter().any(|x| x.is_finite() && !won(*x))) { return Err(format!("odd USD/KRW value {x:?}")) }
    let to = rows.last().map_or(0, |r| r.0);
    merge(&p, "timestamp", &OHLC[..4], false, rows)?;
    if now - to > 5 * cal::DAY_MS { return Err(format!("USD/KRW stopped at {}", cal::iso(to / cal::DAY_MS))) }      // a weekend plus up to two holidays is normal
    Ok(())
}

fn funding(d: &Door, data: &Path, coin: &str) -> Res<()> {
    let p = there(data.join(format!("futures/OKX_{coin}USDT_funding.parquet")))?;
    let (id, now) = (format!("{coin}-USDT-SWAP"), (d.clock)());
    let times = || -> Res<Vec<i64>> { let mut t: Vec<i64> = read_cols(&p, &["timestamp"])?.remove(0).i()?.into_iter().map(|t| t / 1_000_000).collect(); t.sort_unstable(); Ok(t) };
    let hole = |t: &[i64]| t.windows(2).find(|w| w[1] - w[0] > FUNDING_GAP && now - w[1] < FUNDING_BACK).map(|w| (w[0], w[1]));
    let old = times()?;
    let last = hole(&old).map(|h| h.0).or(old.last().copied()).unwrap_or(0);      // if the last run left a hole, start from there
    let (mut out, mut after, mut seen): (Rows, String, i64) = (vec![], String::new(), i64::MAX);
    loop {
        let u = format!("https://www.okx.com/api/v5/public/funding-rate-history?instId={id}&limit=100{after}");
        let page: Rows = d.ask(&[Ask::of(u)], WAIT_MS, |_, v| {
            let n = |x: &Value| x.as_str().and_then(|s| s.parse::<f64>().ok());
            let one = |x: &Value| Some((n(&x["fundingTime"])? as i64, vec![n(&x["realizedRate"]).or_else(|| n(&x["fundingRate"])).filter(|r| r.abs() < 1.0 && x["instId"] == id.as_str())?]));      // a settlement that has just ended has no realized rate yet
            let r = v["data"].as_array().filter(|_| v["code"] == "0").and_then(|a| a.iter().map(one).collect::<Option<Rows>>()).ok_or_else(|| format!("{coin} funding: odd answer shape"));
            (r.is_ok(), r)
        }).pop().ok_or("not asked")??;
        let Some(old) = page.iter().map(|x| x.0).min() else { break };
        out.extend(page);
        if old <= last || old >= seen { break }      // stop too when an answer does not go further back (the same page again) — a shortfall shows below
        seen = old;
        after = format!("&after={old}");
    }
    if out.is_empty() { return Err(format!("{coin} funding: empty answer")) }
    merge(&p, "timestamp", &["rate"], false, out)?;
    let t = times()?;
    let at = |ms: i64| at_runtime::replay::iso_naive(ms * 1000);
    if let Some((a, b)) = hole(&t) { return Err(format!("{coin} funding: {} ~ {} is missing (what came is saved)", at(a), at(b))) }
    match t.last() { Some(x) if now - x <= FUNDING_GAP => Ok(()), x => Err(format!("{coin} funding: the last settlement is old {}", x.map_or("none".into(), |x| at(*x)))) }
}

fn intraday(d: &Door, data: &Path, sym: &str, (iv, days, step): (&str, i64, i64), now: i64) -> Res<()> {
    let p = there(data.join(format!("us_intraday/{sym}_{iv}.parquet")))?;
    let open = |t: i64| cal::session(cal::ny_day(t)).is_some_and(|(o, c)| (o..c).contains(&t));      // one more row with only the close comes at the closing time
    let rows: Rows = yahoo(d, sym, iv, days, now)?.into_iter().map(|(t, v)| (t * 1000, v)).filter(|(t, _)| open(*t) && t + step <= now).collect();
    let (o, c) = cal::session(cal::last_done(now)).ok_or("the last session is unknown")?;
    let (want, got, end) = ((c - o + step - 1) / step, rows.iter().filter(|r| (o..c).contains(&r.0)).count() as i64, rows.iter().any(|r| r.0 < c && r.0 + step >= c));
    merge(&p, "open_time", &OHLC, true, rows)?;
    if !end || got * 20 < want * 19 { return Err(format!("{sym} {iv}: too few bars of the last session {got}/{want} (what came is saved)")) }      // large symbols, hardly a minute without trades
    Ok(())
}

/// Three daily jobs: (name, how many ms after the start of the day — UTC). Intraday bars come after the market close and the daily bars.
const JOBS: [(&str, i64); 3] = [("USD/KRW", HOUR / 3), ("OKX funding", HOUR / 6), ("US intraday bars", 23 * HOUR)];
/// done = the last day each job was done, next = when to try again after a failure
#[derive(Default)]
pub struct Archive { pub data: PathBuf, done: [Option<i64>; 3], next: [i64; 3], told: [Option<i64>; 3] }
impl Archive {
    pub fn new(data: PathBuf) -> Self { Archive { data, ..Default::default() } }
    /// Does what is due. One failure does not stop the others; a failed job is tried again an hour later (told once a day). Returns what to alert.
    pub fn step(&mut self, door: &Door) -> Vec<String> {
        let mut out = vec![];
        for (i, (what, at)) in JOBS.iter().enumerate() {
            let now = (door.clock)();
            let day = Some((now - at).div_euclid(cal::DAY_MS));
            if self.done[i] == day || now < self.next[i] { continue }
            let d = &self.data;
            let bad: Vec<String> = match i {
                0 => vec![fx(door, d, now)],
                1 => FUNDING.iter().map(|c| funding(door, d, c)).collect(),
                _ => STOCKS.iter().flat_map(|s| INTRADAY.map(|iv| (s, iv))).map(|(s, iv)| intraday(door, d, s, iv, (door.clock)())).collect(),
            }.into_iter().filter_map(Result::err).collect();
            if bad.is_empty() { self.done[i] = day; println!("{what} fetched"); continue }
            self.next[i] = (door.clock)() + HOUR;
            eprintln!("{what}: {}", bad.join(" · "));
            if self.told[i] != day { self.told[i] = day; out.push(format!("[marketdata] fetching {what} failed for {} (again every hour): {}", bad.len(), bad[0])) }
        }
        out
    }
}
