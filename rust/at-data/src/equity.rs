//! Daily bars, dividends and splits of stocks and ETFs (venue::Stocks answers what differs by country, source::Source what differs by source) — one answer of the source makes two things: ① the files the stock engines read, {symbol}_1d and _div.parquet (prices adjusted for dividends and splits + unit) ② the raw-price bars and the dividend and split records of the quote store.
//! In the Python days these were two modules, one for ① and one for ②, both on yfinance.
use crate::{calendar::{self as cal, Calendar}, gate, query::Action, store::{parquet, put, Added, Row, Series, Writer}, venue::Stocks};
use arrow_array::{ArrayRef, Float64Array, Int64Array, TimestampNanosecondArray};
use at_core::fill::py_naive_str;
use at_runtime::data::{read_candles, read_open_close, Res};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

const DAY_NS: i64 = cal::DAY_MS * 1_000_000;

/// One day. The source's values = in today's number of shares (splits applied, dividends not), adj = the close adjusted for dividends too. Missing = NaN or None (not 0).
#[derive(Clone, Debug)]
pub struct Day { pub day: i64, pub open: f64, pub high: f64, pub low: f64, pub close: f64, pub adj: f64, pub volume: Option<i64> }
/// By date. Dividends and splits are gathered to one per day (dividends = sum, splits = product).
#[derive(Clone, Debug, Default)]
pub struct Daily { pub days: Vec<Day>, pub dividends: Vec<(i64, f64)>, pub splits: Vec<(i64, f64)> }

impl Daily {
    /// The price unit of this answer = the product of all split ratios so far. It must be in the same file as the prices, or the wallet could read the two out of step (matched in rust/at-engines/src/equity.rs rebase).
    pub fn unit(&self) -> f64 { self.splits.iter().map(|x| x.1).product() }

    /// Bars of the engine file: up to the last final day, only days with a close. Open, high and low are adjusted by the same ratio as the close. An open of 0 = missing (left as it is, an exit at the open would fill at 0). A bar the store has given up is left out here too: both hold the same days.
    fn adjusted(&self, c: &dyn Calendar, now_ms: i64) -> Vec<Day> {
        let last = c.last_done(now_ms);
        self.days.iter().filter(|d| d.day <= last && d.adj > 0.0 && d.close > 0.0 && !given_up(c, d, now_ms)).map(|d| {
            let k = d.adj / d.close;
            Day { open: Some(d.open * k).filter(|x| *x > 0.0).unwrap_or(f64::NAN), high: d.high * k, low: d.low * k, close: d.adj, ..d.clone() }
        }).collect()
    }

    /// Bars of the store: the true raw prices with splits undone (times the splits after that day), only days the exchange was open, only final ones, from since (ms).
    pub fn raw(&self, s: &dyn Stocks, since: i64, now_ms: i64) -> Res<(Vec<Row>, Vec<Action>)> {
        let c = s.calendar();
        let bar = |d: i64| self.days.binary_search_by_key(&d, |x| x.day).is_ok() || self.days.last().is_none_or(|x| x.day < d);
        if let Some(x) = self.dividends.iter().chain(&self.splits).find(|x| x.0 >= c.day_of(since) && !bar(x.0)) { return Err(format!("a dividend or split is on a day without a bar: {} {}", cal::iso(x.0), x.1)) }
        let at = |v: &[(i64, f64)], d: i64| v.iter().find(|x| x.0 == d).map_or(0.0, |x| x.1);
        let (mut rows, mut acts, last) = (vec![], vec![], c.last_done(now_ms));
        for d in self.days.iter().filter(|d| d.day <= last) {
            let Some((t, _)) = c.session(d.day).filter(|x| x.0 >= since) else { continue };
            if [d.open, d.high, d.low, d.close].iter().all(|x| x.is_nan()) { continue }      // an empty row = a bar we did not get. A partly empty row is stopped by the gate
            let k: f64 = self.splits.iter().filter(|x| x.0 > d.day).map(|x| x.1).product();
            rows.push(Row { open_time: t, open: d.open * k, high: d.high * k, low: d.low * k, close: d.close * k, base_vol: d.volume.map_or(f64::NAN, |v| v as f64 / k), quote_vol: None, source: s.source().mark().into(), ingested_at: now_ms, gate_version: 0, flag: 0 });
            let a = Action { open_time: t, dividend: at(&self.dividends, d.day), split: at(&self.splits, d.day) };
            if a.dividend > 0.0 || a.split > 0.0 { acts.push(a) }
        }
        Ok((rows, acts))
    }

    /// Days from `from` on that the calendar calls closed although shares changed hands at a price: the calendar is wrong there. A row without a trade is no evidence — the source fills some holidays with the day before.
    pub fn off_calendar(&self, c: &dyn Calendar, from: i64) -> Vec<i64> {
        let known = from..=c.known_to().unwrap_or(i64::MAX);
        self.days.iter().filter(|d| known.contains(&d.day) && c.session(d.day).is_none() && d.close > 0.0 && d.volume.is_some_and(|v| v > 0)).map(|d| d.day).collect()
    }
}

/// Replaces both engine files whole with the new answer (never mixed — all prices of one file must share one unit). If it does not join up with the old file, nothing is written and it is an error. Returns the number of daily bars.
pub fn write_files(c: &dyn Calendar, dir: &Path, sym: &str, y: &Daily, now_ms: i64) -> Res<usize> {
    let rows = y.adjusted(c, now_ms);
    if rows.is_empty() { return Err(format!("{sym}: the answer has no finished daily bar")) }
    let p = dir.join(format!("{sym}_1d.parquet"));
    let old = read_open_close(&p);
    if let (Err(e), true) = (&old, p.exists()) { eprintln!("{sym}: could not read the old daily bar file, replaced without a comparison: {e}") }
    if let Ok((old, unit)) = old {
        let new: HashMap<String, f64> = rows.iter().map(|r| (cal::iso(r.day), r.close)).collect();
        let mut lost: Vec<&String> = old.iter().map(|x| &x.0).filter(|d| !new.contains_key(*d)).collect();
        if !lost.is_empty() {      // only a day whose old bar was malformed itself may go: an answer with a hole in it must not cost a good one. The margin = rounding of the adjusted prices
            let bad: HashSet<String> = read_candles(&p)?.iter().filter(|r| gate::malformed([r.open, r.high * (1.0 + 1e-9), r.low * (1.0 - 1e-9), r.close], r.volume).is_some()).map(|r| cal::iso(r.t as i64 / 86_400)).collect();
            lost.retain(|d| !bad.contains(*d));
        }
        if let Some(d) = lost.first() { return Err(format!("{sym}: {} old days are missing from the answer ({d} and others) — not mixed, the old file stays as it is. If this goes on, delete the file and fetch it anew", lost.len())) }
        // The ratio by which prices changed must be the ratio by which the unit changed: writing an answer with a split record missing, or with only the prices split, would halve the wallet. Dividend adjustment does not move this much in a few days
        if let (Some(u), Some((d, (_, c)))) = (unit, old.iter().rev().find(|x| new.contains_key(&x.0))) {
            let gap = c / new[d] / (y.unit() / u);
            if !(0.87..1.15).contains(&gap) { return Err(format!("{sym}: the close of {d} is off from the old file ({gap:.3}x) — the split record (unit {u} → {}) and the prices of this answer do not fit together, the old file stays as it is", y.unit())) }
        }
    }
    let day = |d: Vec<i64>| -> ArrayRef { Arc::new(TimestampNanosecondArray::from_iter_values(d.into_iter().map(|d| d * DAY_NS))) };
    let f = |g: fn(&Day) -> f64| -> ArrayRef { Arc::new(rows.iter().map(|r| Some(g(r)).filter(|x| x.is_finite())).collect::<Float64Array>()) };
    let b = parquet(vec![
        ("open_time", day(rows.iter().map(|r| r.day).collect())), ("open", f(|r| r.open)), ("high", f(|r| r.high)), ("low", f(|r| r.low)), ("close", f(|r| r.close)),
        ("volume", Arc::new(rows.iter().map(|r| r.volume).collect::<Int64Array>())), ("unit", Arc::new(Float64Array::from(vec![y.unit(); rows.len()]))),
    ])?;
    if !y.dividends.is_empty() {      // dividends first: once the price file shows the day, the dividend is already there (day.rs lets the engine go on when it sees the price file)
        put(&dir.join(format!("{sym}_div.parquet")), &parquet(vec![("ex_date", day(y.dividends.iter().map(|x| x.0).collect())), ("amount", Arc::new(Float64Array::from_iter_values(y.dividends.iter().map(|x| x.1))))])?)?;
    }
    put(&p, &b)?;
    Ok(rows.len())
}

/// How many bars store writes at a time. One daily bar is one file, so writing a first registration (10 years) whole would keep the new bars of other series waiting for those 20-odd seconds (measured at the 12-26 switch).
pub const PART: usize = 60;
/// A malformed bar this old is not going to be corrected by the source: it is left out and reported, so that it does not hold back every bar after it. A newer one (a source can leave a close empty for hours) may still be: the days before it are stored now, the gate refuses the rest until it is whole.
const GIVEN_UP_MS: i64 = 30 * cal::DAY_MS;
fn given_up(c: &dyn Calendar, d: &Day, now_ms: i64) -> bool {
    c.session(d.day).map_or(d.day * cal::DAY_MS, |x| x.0) < now_ms - GIVEN_UP_MS && gate::malformed([d.open, d.high, d.low, d.close], d.volume.map_or(f64::NAN, |v| v as f64)).is_some()
}
/// How far back a dividend is looked for that was not there with its bar.
const LATE_MS: i64 = 60 * cal::DAY_MS;
/// Puts in final bars the store does not have yet, with the dividends and splits of that span, oldest first, up to PART (added == PART means there may be more). seed (ms) = where to start when the store is empty.
pub fn store(w: &mut Writer, s: &Series, y: &Daily, seed: i64, now_ms: i64) -> Res<Added> {
    let since = w.last(s)?.map_or(seed, |r| r.open_time + 1);
    let (mut rows, mut acts) = y.raw(stocks(s)?, since, now_ms).map_err(|e| format!("{}: {e}", s.key))?;
    let mut left = vec![];
    rows.retain(|r| gate::defect(s, r, now_ms).filter(|_| r.open_time < now_ms - GIVEN_UP_MS).map(|why| left.push((r.open_time, why))).is_none());
    rows.truncate(rows.iter().position(|r| gate::defect(s, r, now_ms).is_some()).filter(|i| *i > 0).unwrap_or(PART).min(PART));
    left.retain(|x| rows.last().is_none_or(|r| x.0 < r.open_time));
    acts.retain(|a| rows.last().is_some_and(|r| a.open_time <= r.open_time));
    // A dividend the source shows only after the bar of its day was stored (a late split needs nothing: its bar is stopped as a jump and comes with it)
    let c = stocks(s)?.calendar();
    acts.extend(y.dividends.iter().filter_map(|(d, x)| Some(Action { open_time: c.session(*d)?.0, dividend: *x, split: 0.0 })).filter(|a| a.dividend > 0.0 && ((since - LATE_MS).max(seed)..since).contains(&a.open_time)));
    w.add_actions(s, &acts, now_ms)?;
    let mut out = w.append(s, rows, 0.01, now_ms)?;
    w.settle(s, now_ms)?;
    out.rejected += left.len();
    if let (Some(x), true) = (left.first(), out.why.is_empty()) { out.why = format!("saved without {} old bars that did not pass the gate ({} {} and others)", left.len(), py_naive_str(x.0 * 1000), x.1) }
    Ok(out)
}

fn stocks(s: &Series) -> Res<&'static dyn Stocks> { s.stocks().ok_or_else(|| format!("{}: not a stock series", s.key)) }
/// Writes one answer to the engine files (files = folder) and to the store. When one is blocked the other is still written — so that a bar stopped by the store's gate does not stop the stock engines, nor the other way round.
pub fn keep(w: &mut Writer, s: &Series, files: Option<&Path>, sym: &str, y: &Daily, seed: i64, now_ms: i64) -> (Res<usize>, Res<Added>) {
    (files.map_or(Ok(0), |d| write_files(stocks(s)?.calendar(), d, sym, y, now_ms)), store(w, s, y, seed, now_ms))
}
