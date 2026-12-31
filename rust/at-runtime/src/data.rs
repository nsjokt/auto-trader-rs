//! Bar file reading — the same rows as the old Python readers (backtest/replay/data.candles, the hourly loader, replay_run._read_minutes).
use arrow_array::{Array, ArrayRef, Float32Array, Float64Array, Int64Array, RecordBatch, StringArray, TimestampMicrosecondArray, TimestampMillisecondArray, TimestampNanosecondArray, TimestampSecondArray, UInt64Array};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::arrow::ProjectionMask;

use std::path::{Path, PathBuf};

/// One bar. t = epoch seconds of its open (Python datetime → timestamp: to the microsecond).
#[derive(Clone, Debug, PartialEq)]
pub struct Candle { pub t: f64, pub open: f64, pub high: f64, pub low: f64, pub close: f64, pub volume: f64 }

/// Columns of 1-minute bars (in time order). t = epoch seconds (whole, rounded down).
#[derive(Debug, Default)]
pub struct Minutes { pub t: Vec<f64>, pub o: Vec<f64>, pub h: Vec<f64>, pub l: Vec<f64>, pub c: Vec<f64> }

pub type Res<T> = Result<T, String>;

/// Reads columns by name as i64 (times = ns, integers), f64 or text (an empty cell: text = empty text, number or time = NaN, so it cannot be read as a time). A time column is a Timestamp (ns, with or without tz — UTC ns) or Int64.
pub fn read_cols(path: &Path, names: &[&str]) -> Res<Vec<Col>> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let b = ParquetRecordBatchReaderBuilder::try_new(f).map_err(|e| format!("{}: {e}", path.display()))?;
    let schema = b.parquet_schema();
    let idx: Vec<usize> = names.iter().map(|n| {
        schema.columns().iter().position(|c| c.name() == *n).ok_or_else(|| format!("{}: no column {n}", path.display()))
    }).collect::<Res<_>>()?;
    let mask = ProjectionMask::leaves(schema, idx);
    let reader = b.with_projection(mask).build().map_err(|e| e.to_string())?;
    let mut out: Vec<Col> = names.iter().map(|_| Col::F(vec![])).collect();
    let mut first = true;
    for batch in reader {
        let batch: RecordBatch = batch.map_err(|e| e.to_string())?;
        for (k, n) in names.iter().enumerate() {
            let a: &ArrayRef = batch.column_by_name(n).ok_or_else(|| format!("{}: no column {n}", path.display()))?;
            let piece = to_col(a).ok_or_else(|| format!("{}: column {n} has an unknown type {:?}", path.display(), a.data_type()))?;
            if first { out[k] = piece } else { out[k].extend(piece).map_err(|e| format!("{}: column {n} {e}", path.display()))? }
        }
        first = false;
    }
    Ok(out)
}

/// The column names in the file.
pub fn columns(path: &Path) -> Res<Vec<String>> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let b = ParquetRecordBatchReaderBuilder::try_new(f).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(b.parquet_schema().columns().iter().map(|c| c.name().to_string()).collect())
}

#[derive(Debug)]
pub enum Col { I(Vec<i64>), F(Vec<f64>), S(Vec<String>) }

impl Col {
    fn extend(&mut self, o: Col) -> Res<()> {
        match (&mut *self, o) {
            (Col::I(a), Col::I(b)) => a.extend(b), (Col::S(a), Col::S(b)) => a.extend(b),
            (Col::S(_), _) | (_, Col::S(_)) => return Err("mixed types".into()),
            (_, o) => { let mut a = std::mem::replace(self, Col::F(vec![])).f()?; a.extend(o.f()?); *self = Col::F(a) }      // only one of the chunks has empty cells
        }
        Ok(())
    }
    pub fn i(self) -> Res<Vec<i64>> { match self { Col::I(v) => Ok(v), _ => Err("expected an integer column".into()) } }
    pub fn f(self) -> Res<Vec<f64>> { match self { Col::F(v) => Ok(v), Col::I(v) => Ok(v.into_iter().map(|x| x as f64).collect()), _ => Err("expected a number column".into()) } }
    pub fn s(self) -> Res<Vec<String>> { match self { Col::S(v) => Ok(v), _ => Err("expected a text column".into()) } }
}

fn to_col(a: &ArrayRef) -> Option<Col> {
    let any = a.as_any();
    let nan = |i: usize| a.is_null(i);
    let ints = |v: &dyn Fn(usize) -> i64| Some(if a.null_count() == 0 { Col::I((0..a.len()).map(v).collect()) } else { Col::F((0..a.len()).map(|i| if nan(i) { f64::NAN } else { v(i) as f64 }).collect()) });      // an empty cell is not read as 0 (the year 1970, no volume)
    if let Some(x) = any.downcast_ref::<TimestampNanosecondArray>() { return ints(&|i| x.value(i)) }
    if let Some(x) = any.downcast_ref::<TimestampMicrosecondArray>() { return ints(&|i| x.value(i) * 1_000) }
    if let Some(x) = any.downcast_ref::<TimestampMillisecondArray>() { return ints(&|i| x.value(i) * 1_000_000) }
    if let Some(x) = any.downcast_ref::<TimestampSecondArray>() { return ints(&|i| x.value(i) * 1_000_000_000) }
    if let Some(x) = any.downcast_ref::<Int64Array>() { return ints(&|i| x.value(i)) }
    if let Some(x) = any.downcast_ref::<UInt64Array>() { return ints(&|i| x.value(i) as i64) }
    if let Some(x) = any.downcast_ref::<Float64Array>() {
        return Some(Col::F((0..x.len()).map(|i| if nan(i) { f64::NAN } else { x.value(i) }).collect()));
    }
    if let Some(x) = any.downcast_ref::<Float32Array>() { return Some(Col::F((0..x.len()).map(|i| if nan(i) { f64::NAN } else { x.value(i) as f64 }).collect())); }
    if let Some(x) = any.downcast_ref::<StringArray>() { return Some(Col::S((0..x.len()).map(|i| if nan(i) { String::new() } else { x.value(i).into() }).collect())); }
    None
}

/// ns → Python datetime (cut to microseconds) → timestamp in seconds.
fn ns_to_secs(ns: i64) -> f64 { (ns.div_euclid(1000)) as f64 / 1e6 }

/// Bars that a replay leaves out: a time that is there twice, a bar without a price (file → how many). `at-bot replay` writes it beside the result.
pub static LEFT_OUT: std::sync::Mutex<std::collections::BTreeMap<String, usize>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
fn left_out(path: &Path, n: usize) { if n > 0 { LEFT_OUT.lock().unwrap_or_else(|e| e.into_inner()).insert(path.display().to_string(), n); } }
fn twice(t: impl Iterator<Item = i64>) -> usize {
    let mut s: Vec<i64> = t.collect();
    s.sort_unstable();
    s.windows(2).filter(|w| w[0] == w[1]).count()
}

fn ohlcv(path: &Path) -> Res<Vec<(i64, [f64; 5])>> {
    let mut c = read_cols(path, &["open_time", "open", "high", "low", "close", "volume"])?.into_iter();
    let t = c.next().unwrap().i()?;
    let v: Vec<Vec<f64>> = c.map(|x| x.f()).collect::<Res<_>>()?;
    if let Some(i) = (0..t.len()).find(|&i| !v[3][i].is_nan() && v[..3].iter().any(|c| c[i].is_nan())) { return Err(format!("{}: empty value in the bar of {}", path.display(), day_iso(t[i]))) }      // an empty high or low would look like a stop or target that was never touched
    Ok((0..t.len()).map(|i| (t[i], [v[0][i], v[1][i], v[2][i], v[3][i], v[4][i]])).collect())
}

fn to_candle((t, v): (i64, [f64; 5])) -> Candle {
    Candle { t: ns_to_secs(t), open: v[0], high: v[1], low: v[2], close: v[3], volume: v[4] }
}

/// backtest/replay/data.candles (without resampling): sort by time → first row of equal times → drop closes that are NaN or ≤ 0.
pub fn read_candles(path: &Path) -> Res<Vec<Candle>> {
    let mut rows = ohlcv(path)?;
    let all = rows.len();
    rows.sort_by_key(|r| r.0);                       // stable sort (equal times keep the order of the file — the pandas default is not stable: the golden shows it when there are duplicates)
    rows.dedup_by_key(|r| r.0);
    rows.retain(|r| r.1[3] > 0.0);                   // NaN > 0 is false
    left_out(path, all - rows.len());
    Ok(rows.into_iter().map(to_candle).collect())
}

/// The old hourly loader: files joined in order, the earlier file wins at the same time, then sorted by time. No value filtering.
pub fn load_1h(files: &[PathBuf]) -> Res<Vec<Candle>> {
    let mut rows = vec![];
    for f in files.iter().filter(|f| f.exists()) {                      // one of the files is enough, earlier or later — none at all is an error below
        let r = ohlcv(f)?;
        if r.iter().any(|x| x.1[3].is_nan()) { return Err(format!("{}: a bar without a close", f.display())) }
        left_out(f, twice(r.iter().map(|x| x.0)));
        rows.extend(r);
    }
    if rows.is_empty() { return Err(format!("no 1-hour bar file: {files:?}")); }
    rows.sort_by_key(|r| r.0);                       // stable sort + dropping equal neighbours = the first file's row (a hash set was 70% of the replay time, profile of 12-22)
    rows.dedup_by_key(|r| r.0);
    Ok(rows.into_iter().map(to_candle).collect())
}

/// core/sim_runner.funding_rows: the exchange's own history (real, may be missing) + the full Binance history (base, required) only for the time before it begins. (ms, rate) in time order.
pub fn read_funding(real: &Path, base: &Path) -> Res<Vec<(i64, f64)>> {
    let rows = |p: &Path| -> Res<Vec<(i64, f64)>> {
        let mut c = read_cols(p, &["timestamp", "rate"])?.into_iter();
        let (t, r) = (c.next().unwrap().i()?, c.next().unwrap().f()?);
        if let Some(x) = r.iter().find(|x| x.is_nan() || x.abs() >= 1.0) { return Err(format!("{}: odd funding rate {x}", p.display())) }
        Ok(t.into_iter().zip(r).collect())
    };
    let mut out = if real.exists() { rows(real)? } else { vec![] };
    let from = out.iter().map(|x| x.0).min().unwrap_or(i64::MAX);
    out.extend(rows(base)?.into_iter().filter(|x| x.0 < from));
    out.sort_by_key(|x| x.0);
    Ok(out.into_iter().map(|(t, r)| (t.div_euclid(1_000_000), r)).collect())
}

fn day_iso(ns: i64) -> String { crate::replay::iso_naive(ns.div_euclid(1000))[..10].to_string() }
/// Daily stock bars by date: (date, (open, close)), first row of a day (without an open column the close — the pinned test files) + the unit of those prices = the product of all split ratios so far (written into the same file by the collector. None = an old file without the column).
pub fn read_open_close(path: &Path) -> Res<(Vec<(String, (f64, f64))>, Option<f64>)> {
    let read = |o: &str, unit: bool| -> Res<(Vec<(i64, (f64, f64))>, Option<f64>)> {
        let names = ["open_time", o, "close", "unit"];
        let mut c = read_cols(path, &names[..if unit { 4 } else { 3 }])?.into_iter();
        let (t, a, b) = (c.next().unwrap().i()?, c.next().unwrap().f()?, c.next().unwrap().f()?);
        let u = c.next().map(|x| x.f()).transpose()?;
        if u.as_ref().is_some_and(|u| u.iter().any(|x| !(*x > 0.0 && *x == u[0]))) { return Err(format!("{}: the unit column is empty or differs between rows — the received data is mixed", path.display())) }
        Ok((t.into_iter().zip(a.into_iter().zip(b)).collect(), u.and_then(|u| u.first().copied())))
    };
    let has = |n: &str| -> Res<bool> { columns(path).map(|c| c.iter().any(|x| x == n)) };
    let (mut v, unit) = read(if has("open")? { "open" } else { "close" }, has("unit")?)?;
    v.sort_by_key(|x| x.0);
    v.dedup_by_key(|x| x.0);
    Ok((v.into_iter().map(|(t, x)| (day_iso(t), x)).collect(), unit))
}
/// Dividends per share: (ex-date, amount).
pub fn read_dividends(path: &Path) -> Res<Vec<(String, f64)>> {
    let mut c = read_cols(path, &["ex_date", "amount"])?.into_iter();
    let (t, a) = (c.next().unwrap().i()?, c.next().unwrap().f()?);
    if let Some(x) = a.iter().find(|x| x.is_nan() || **x < 0.0) { return Err(format!("{}: odd dividend amount {x}", path.display())) }
    Ok(t.into_iter().map(day_iso).zip(a).collect())
}

/// A table of daily closes (exchange rate): (days since 1970-01-01, close) by date, without the days that have no close.
pub fn read_daily(path: &Path) -> Res<Vec<(i64, f64)>> {
    let mut c = read_cols(path, &["timestamp", "close"])?.into_iter();
    let (t, v) = (c.next().unwrap().i()?, c.next().unwrap().f()?);
    let mut out: Vec<(i64, f64)> = t.into_iter().map(|t| t.div_euclid(86_400_000_000_000)).zip(v).filter(|x| !x.1.is_nan()).collect();
    out.sort_by_key(|x| x.0);
    Ok(out)
}

/// replay_run._perp_days (M96): joins the 1-minute files (for the same minute the earlier file wins) into UTC days — open = first minute of the day, high and low = the whole day, close = last minute.
/// Volume is 0 (the file's volume column is f32, and the listing engine that reads these bars looks at the price path only).
pub fn minute_days(files: &[PathBuf]) -> Res<Vec<Candle>> { Ok(days_of(&read_minutes(files)?)) }
pub fn days_of(m: &Minutes) -> Vec<Candle> {
    const DAY_S: f64 = 86_400.0;
    let mut out: Vec<Candle> = vec![];
    for i in 0..m.t.len() {
        let d = (m.t[i] / DAY_S).floor() * DAY_S;
        match out.last_mut() {
            Some(c) if c.t == d => { c.high = c.high.max(m.h[i]); c.low = c.low.min(m.l[i]); c.close = m.c[i]; }
            _ if m.t[i] == d => out.push(Candle { t: d, open: m.o[i], high: m.h[i], low: m.l[i], close: m.c[i], volume: 0.0 }),
            _ => {}                                   // a day that does not start at midnight (listing day, missing minutes) — a price from later in the day is not used as the midnight price
        }
    }
    out
}

/// replay_run._read_minutes: joins the files that exist, first row of equal times, in time order, t = ns // 1e9.
pub fn read_minutes(files: &[PathBuf]) -> Res<Minutes> {
    let mut rows: Vec<(i64, [f64; 4])> = vec![];
    for f in files.iter().filter(|f| f.exists()) {                      // as in load_1h
        let mut c = read_cols(f, &["open_time", "open", "high", "low", "close"])?.into_iter();
        let t = c.next().unwrap().i()?;
        let v: Vec<Vec<f64>> = c.map(|x| x.f()).collect::<Res<_>>()?;
        if v.iter().flatten().any(|x| x.is_nan()) { return Err(format!("{}: a minute bar with an empty value", f.display())) }
        left_out(f, twice(t.iter().copied()));
        rows.extend((0..t.len()).map(|i| (t[i], [v[0][i], v[1][i], v[2][i], v[3][i]])));
    }
    if rows.is_empty() { return Err(format!("no 1-minute bar file: {files:?}")); }
    rows.sort_by_key(|r| r.0);
    rows.dedup_by_key(|r| r.0);
    let mut m = Minutes::default();
    for (t, v) in rows {
        m.t.push(t.div_euclid(1_000_000_000) as f64);
        m.o.push(v[0]); m.h.push(v[1]); m.l.push(v[2]); m.c.push(v[3]);
    }
    Ok(m)
}
