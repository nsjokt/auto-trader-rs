//! Fetches replay data — fills the files `at-bot replay` reads (bars, funding, 1m bars, exchange rate, listing list) up to now. Called by the parity watch and the settlement. Brought over from the old Python fetchers.
//! The checks that stop a replay are made when the spec is made (at-engines/src/inputs.rs). Here only missing spans are fetched, and the reason is returned for what did not come.
//! 1m bars come only from the bar API, which gives the same values as the bundle files (data.binance.vision) — one way instead of a bundle a day late plus a second way for what follows it.
use crate::web::{json, num, Get};
use crate::Res;
use arrow_array::{new_null_array, ArrayRef, Float32Array, Float64Array, Int32Array, Int64Array, RecordBatch, StringArray, TimestampMicrosecondArray, TimestampMillisecondArray, TimestampNanosecondArray, UInt32Array};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use at_engines::registry::{self, Feed};
use at_runtime::data::read_cols;
use at_runtime::replay::{iso_naive, parse_iso};
use parquet::arrow::{arrow_reader::ParquetRecordBatchReaderBuilder, ArrowWriter};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;
const DAY: i64 = 24 * HOUR;
/// Only a hole longer than this counts as 'missing' (same as the '5 missing minutes' of inputs.rs).
const HOLE: i64 = 5 * MIN;
/// An inner hole older than this is time the exchange was down — it is not asked for again every time.
const HOLE_BACK: i64 = 45 * DAY;
const SPOT: &str = "https://api.binance.com/api/v3";
const PERP: &str = "https://fapi.binance.com/fapi/v1";

/// The holes the exchange has no bars for either: file → [first missing bar, next bar] (ms). `at-lab data --fetch` asks and writes it.
pub const HOLES: &str = "holes.json";
/// A bar that opens this many times above or below the close before it is another unit or another coin's data. In the 1,116 coin files of 2026-12-31 the widest real step was 1.97 and the next ones 10 and 1000, two coins with a new unit.
/// shortcut: a new unit of less than 2 to 1 passes, look closer when one turns up.
pub const JUMP: f64 = 2.0;
/// What the settlement has to say about the hour and day bars it reads — the fetch goes on. Printed by `main`, one line each behind WARN; at-ops passes the lines on.
pub static TOLD: Mutex<Vec<String>> = Mutex::new(vec![]);
pub const WARN: &str = "⚠️ ";

#[cfg(private)]
#[path = "private/listing_data.rs"]
mod listing_data;

/// New rows: times (ms) and columns. sym = the value for the text column `symbol`.
#[derive(Default)]
pub struct Rows { pub t: Vec<i64>, pub cols: Vec<(&'static str, Vec<f64>)>, pub sym: String }
impl Rows {
    fn new(names: &[&'static str]) -> Rows { Rows { cols: names.iter().map(|n| (*n, vec![])).collect(), ..Default::default() } }
    fn push(&mut self, t: i64, v: &[f64]) { self.t.push(t); for (c, x) in self.cols.iter_mut().zip(v) { c.1.push(*x) } }
    /// Keeps only rows whose time fits.
    fn only(&mut self, f: impl Fn(i64) -> bool) {
        let keep: Vec<bool> = self.t.iter().map(|t| f(*t)).collect();
        for c in &mut self.cols { let mut k = keep.iter(); c.1.retain(|_| *k.next().unwrap()) }
        let mut k = keep.iter();
        self.t.retain(|_| *k.next().unwrap());
    }
}

fn schema(tcol: &str, r: &Rows, utc: bool) -> Schema {
    let mut f = vec![Field::new(tcol, DataType::Timestamp(TimeUnit::Nanosecond, utc.then(|| "UTC".into())), true)];
    f.extend(r.cols.iter().map(|c| Field::new(c.0, DataType::Float64, true)));
    Schema::new(f)
}
fn column(f: &Field, tcol: &str, r: &Rows) -> Res<ArrayRef> {
    let at = |t: &[i64]| -> Res<ArrayRef> {
        Ok(match f.data_type() {
            DataType::Timestamp(TimeUnit::Nanosecond, z) => Arc::new(TimestampNanosecondArray::from_iter_values(t.iter().map(|x| x * 1_000_000)).with_timezone_opt(z.clone())),
            DataType::Timestamp(TimeUnit::Microsecond, z) => Arc::new(TimestampMicrosecondArray::from_iter_values(t.iter().map(|x| x * 1000)).with_timezone_opt(z.clone())),
            DataType::Timestamp(TimeUnit::Millisecond, z) => Arc::new(TimestampMillisecondArray::from(t.to_vec()).with_timezone_opt(z.clone())),
            d => return Err(format!("time column {} of unknown type {d:?}", f.name())),
        })
    };
    if f.name() == tcol { return at(&r.t) }
    if f.name() == "symbol" { return Ok(Arc::new(StringArray::from(vec![r.sym.as_str(); r.t.len()]))) }
    let Some((_, v)) = r.cols.iter().find(|c| c.0 == f.name()) else { return Ok(new_null_array(f.data_type(), r.t.len())) };
    Ok(match f.data_type() {
        DataType::Float64 => Arc::new(Float64Array::from(v.clone())),
        DataType::Float32 => Arc::new(v.iter().map(|x| Some(*x as f32)).collect::<Float32Array>()),
        DataType::Int64 => Arc::new(v.iter().map(|x| Some(*x as i64)).collect::<Int64Array>()),
        DataType::Int32 => Arc::new(v.iter().map(|x| Some(*x as i32)).collect::<Int32Array>()),
        DataType::Timestamp(..) => return at(&v.iter().map(|x| *x as i64).collect::<Vec<_>>()),
        d => return Err(format!("column {} of unknown type {d:?}", f.name())),
    })
}

/// Merges new rows into the file: at the same time the new row wins (a running bar becomes the closed one), by time, every column of the file stays (empty where the new rows do not have it). No new rows = left as it is. utc = does the time column of a new file carry a zone (1m bar files)?
/// An old file that cannot be read is an error — a long history is not overwritten with short new data.
pub fn merge(p: &Path, tcol: &str, new: &Rows, utc: bool) -> Res<usize> {
    if new.t.is_empty() { return Ok(0) }
    let e = |x: &dyn std::fmt::Display| format!("{}: {x}", p.display());
    let (sch, mut parts) = if p.exists() {
        let r = ParquetRecordBatchReaderBuilder::try_new(std::fs::File::open(p).map_err(|x| e(&x))?).map_err(|x| e(&x))?;
        let s = Arc::new(Schema::new(r.schema().fields().iter().map(|f| f.as_ref().clone().with_nullable(true)).collect::<Vec<_>>()));
        (s, r.build().map_err(|x| e(&x))?.collect::<Result<Vec<_>, _>>().map_err(|x| e(&x))?)
    } else { (Arc::new(schema(tcol, new, utc)), vec![]) };
    let before: usize = parts.iter().map(|b| b.num_rows()).sum();
    parts.push(RecordBatch::try_new(sch.clone(), sch.fields().iter().map(|f| column(f, tcol, new)).collect::<Res<_>>().map_err(|x| e(&x))?).map_err(|x| e(&x))?);
    let all = arrow_select::concat::concat_batches(&sch, &parts).map_err(|x| e(&x))?;
    drop(parts);
    let mut t: Vec<i64> = if before > 0 { read_cols(p, &[tcol])?.remove(0).i()? } else { vec![] };
    t.extend(new.t.iter().map(|x| x * 1_000_000));
    let mut order: Vec<u32> = (0..t.len() as u32).collect();
    order.sort_by_key(|i| (t[*i as usize], std::cmp::Reverse(*i)));      // at the same time the later row comes first
    order.dedup_by_key(|i| t[*i as usize]);
    let out = arrow_select::take::take_record_batch(&all, &UInt32Array::from(order)).map_err(|x| e(&x))?;
    let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::create_dir_all(p.parent().unwrap()).map_err(|x| e(&x))?;
    let write = || -> Res<()> {
        let props = parquet::file::properties::WriterProperties::builder().set_compression(parquet::basic::Compression::SNAPPY).build();
        let mut w = ArrowWriter::try_new(std::fs::File::create(&tmp).map_err(|x| e(&x))?, sch.clone(), Some(props)).map_err(|x| e(&x))?;
        w.write(&out).map_err(|x| e(&x))?;
        w.into_inner().map_err(|x| e(&x))?.sync_all().map_err(|x| e(&x))?;
        std::fs::rename(&tmp, p).map_err(|x| e(&x))
    };
    let r = write();
    if r.is_err() { std::fs::remove_file(&tmp).ok(); }      // even if this fails too, the thing to report is the write error
    r.map(|_| new.t.len())
}

/// Do the bars make sense: times on bar boundaries, all values finite and positive, high and low enclosing open and close. If even one does not, the batch is not stored.
fn sane(what: &str, r: Rows, step: i64) -> Res<Rows> {
    let v = |i: usize, k: usize| r.cols[k].1[i];
    let ok = |i: usize| r.t[i] % step == 0 && (0..4).all(|k| v(i, k).is_finite() && v(i, k) > 0.0) && v(i, 1) >= v(i, 0).max(v(i, 3)) && v(i, 2) <= v(i, 0).min(v(i, 3)) && v(i, 4) >= 0.0;
    match (0..r.t.len()).find(|i| !ok(*i)) { Some(i) => Err(format!("{what}: odd bar {} {:?}", stamp(r.t[i]), (0..5).map(|k| v(i, k)).collect::<Vec<_>>())), None => Ok(r) }
}
fn stamp(ms: i64) -> String { iso_naive(ms * 1000)[..16].replace('T', " ") }
/// The check after fetching — did the last time in the file reach `want`? A 200 that was empty or short is caught here.
fn reached(p: &Path, tcol: &str, want: i64) -> Res<()> {
    match times(p, tcol)?.last() {
        None => Err("not one row".into()),
        Some(t) if *t < want => Err(format!("stopped at {} (should reach {})", stamp(*t), stamp(want))),
        _ => Ok(()),
    }
}

/// The times of a file (ms, in order). No file = an empty list.
fn times(p: &Path, tcol: &str) -> Res<Vec<i64>> {
    if !p.exists() { return Ok(vec![]) }
    let mut t: Vec<i64> = read_cols(p, &[tcol])?.remove(0).i()?.into_iter().map(|t| t.div_euclid(1_000_000)).collect();
    t.sort_unstable();
    Ok(t)
}

pub struct Src<'a> { pub data: &'a Path, pub now: i64, pub get: Get<'a>, pub pause: Duration }

impl Src<'_> {
    /// The exchange's limit is shared with the operating programs on the same IP — it rests at every request.
    fn ask(&self, url: &str) -> Res<Value> { std::thread::sleep(self.pause); json(self.get, url) }

    /// Binance bars [a, b) (ms). Asked for from before the listing, they start at the first bar listed.
    fn binance(&self, api: &str, sym: &str, iv: &str, step: i64, a: i64, b: i64) -> Res<Rows> {
        let mut r = Rows::new(&["open", "high", "low", "close", "volume", "close_time", "quote_volume", "trades", "taker_buy_base", "taker_buy_quote"]);
        let mut cur = a;
        while cur < b {
            let v = self.ask(&format!("{api}/klines?symbol={sym}&interval={iv}&startTime={cur}&endTime={}&limit=1000", b - 1))?;
            let rows = v.as_array().ok_or_else(|| format!("{sym} {iv}: shape of the answer {v}"))?;
            for k in rows {
                let x = (0..=10).map(|i| num(&k[i])).collect::<Option<Vec<f64>>>().ok_or_else(|| format!("{sym} {iv}: shape of a bar {k}"))?;
                r.push(x[0] as i64, &x[1..]);
            }
            let Some(last) = r.t.last().filter(|_| !rows.is_empty()) else { break };
            cur = last + step;
        }
        sane(&format!("Binance {sym} {iv}"), r, step)
    }
    /// Upbit bars of `unit` minutes (1440 = daily) from `to` (ms, excluded) back to a (ms).
    fn upbit(&self, coin: &str, unit: i64, a: i64, mut to: i64) -> Res<Rows> {
        let mut r = Rows::new(&["open", "high", "low", "close", "volume"]);
        let kind = if unit == 1440 { "days".to_string() } else { format!("minutes/{unit}") };
        while to > a {
            let v = self.ask(&format!("https://api.upbit.com/v1/candles/{kind}?market=KRW-{coin}&to={}&count=200", &iso_naive(to / 1000 * 1_000_000)[..19]))?;
            let rows = v.as_array().filter(|x| !x.is_empty());
            let Some(rows) = rows else { break };
            for k in rows {
                let x = ["opening_price", "high_price", "low_price", "trade_price", "candle_acc_trade_volume"].iter().map(|n| num(&k[*n])).collect::<Option<Vec<f64>>>().ok_or_else(|| format!("Upbit {coin}: shape of a bar {k}"))?;
                r.push(parse_iso(k["candle_date_time_utc"].as_str().unwrap_or(""))? / 1000, &x);
            }
            let old = *r.t.last().unwrap();
            if old >= to { break }
            to = old;
        }
        sane(&format!("Upbit {coin} {unit}m"), r, unit * MIN)
    }
    /// OKX perpetual bars from `to` (ms, excluded; i64::MAX = the newest) back to a (ms). Volume = contracts (as in the file).
    fn okx(&self, coin: &str, bar: &str, step: i64, a: i64, mut to: i64) -> Res<Rows> {
        let mut r = Rows::new(&["open", "high", "low", "close", "volume", "close_time"]);
        while to > a {
            let (path, after) = if to == i64::MAX { ("candles", String::new()) } else { ("history-candles", format!("&after={to}")) };
            let v = self.ask(&format!("https://www.okx.com/api/v5/market/{path}?instId={coin}-USDT-SWAP&bar={bar}&limit=100{after}"))?;
            let rows = okx_data(coin, &v)?;
            for k in rows {
                let x = (0..=5).map(|i| num(&k[i])).collect::<Option<Vec<f64>>>().ok_or_else(|| format!("OKX {coin}: shape of a bar {k}"))?;
                r.push(x[0] as i64, &[x[1], x[2], x[3], x[4], x[5], x[0] + step as f64]);
            }
            match r.t.last() { Some(old) if !rows.is_empty() && *old < to => to = *old, _ => break }
        }
        sane(&format!("OKX {coin} {bar}"), r, step)
    }

    /// Bybit perpetual bars, from the end back to a (ms).
    fn bybit(&self, coin: &str, iv: &str, step: i64, a: i64, b: i64) -> Res<Rows> {
        let (mut r, mut to) = (Rows::new(&["open", "high", "low", "close", "volume", "turnover", "close_time"]), b - 1);
        while to >= a {
            let v = self.ask(&format!("https://api.bybit.com/v5/market/kline?category=linear&symbol={coin}USDT&interval={iv}&start={a}&end={to}&limit=1000"))?;
            let rows = bybit_list(coin, &v)?;
            for k in rows {
                let x = (0..=6).map(|i| num(&k[i])).collect::<Option<Vec<f64>>>().ok_or_else(|| format!("Bybit {coin}: shape of a bar {k}"))?;
                r.push(x[0] as i64, &[&x[1..], &[x[0] + step as f64]].concat());
            }
            match r.t.last() { Some(old) if !rows.is_empty() && *old <= to => to = *old - 1, _ => break }
        }
        sane(&format!("Bybit {coin} {iv}"), r, step)
    }
    fn bybit_funding(&self, p: &Path, coin: &str) -> Res<()> {
        let (last, mut r, mut to) = (times(p, "timestamp")?.last().copied().unwrap_or(0), Rows::new(&["rate"]), self.now);
        r.sym = format!("{coin}USDT");
        while to > last {
            let v = self.ask(&format!("https://api.bybit.com/v5/market/funding/history?category=linear&symbol={coin}USDT&endTime={to}&limit=200"))?;
            let rows = bybit_list(coin, &v)?;
            for x in rows { r.push(num(&x["fundingRateTimestamp"]).ok_or("no funding time")? as i64, &[num(&x["fundingRate"]).ok_or("no funding value")?]) }
            match r.t.last() { Some(t) if !rows.is_empty() && *t <= to => to = *t - 1, _ => break }
        }
        if last > 0 && r.t.iter().min().is_none_or(|t| *t > last) { return Err(format!("Bybit {coin} funding: does not reach back to the saved end ({})", stamp(last))) }      // an empty answer for a page in the middle
        r.only(|t| t > last);      // 200 at a time, so there are too many at the front
        merge(p, "timestamp", &r, false)?;
        self.paid(p)
    }

    /// One file that the candidate test (at-lab) reads, up to now — its name tells exchange, symbol and interval (at-lab/src/data.rs file). Only files that exist are extended. Only closed bars are stored.
    /// Returns the stored bars that differed from the exchange and were changed (times in ms; the last bar is left out because it used to be stored unfinished). Unfinished bars had once been frozen in when collected (11-22, 461 bars of OKX).
    pub fn file(&self, f: &str) -> Res<Vec<i64>> {
        let (p, stem) = (self.data.join(f), f.strip_suffix(".parquet").ok_or_else(|| format!("{f}: not a bar file"))?);
        let x: Vec<&str> = stem.split(['/', '_']).collect();
        let base = |s: &'_ str| s.strip_suffix("USDT").filter(|b| !b.is_empty()).map(String::from).ok_or_else(|| format!("{f}: unknown symbol"));
        match x[..] {
            ["futures", "OKX", s, "funding"] => return self.okx_funding(&base(s)?).map(|_| vec![]),
            ["futures", "BYBIT", s, "funding"] => return self.bybit_funding(&p, &base(s)?).map(|_| vec![]),
            ["futures", s, "funding", "full"] => return self.funding(&p, &base(s)?, self.now / DAY).and_then(|_| self.paid(&p)).map(|_| vec![]),
            _ => {}
        }
        if !p.exists() { return Err(format!("{f}: a file that does not exist is not extended")) }
        let (step, get) = self.source(f)?;
        let shut = self.now.div_euclid(step) * step;
        let old = ohlc(&p)?;
        let last = old.last().map(|x| x.0);
        self.extend(&p, step, 0, &|a| { let mut r = get(a, shut)?;
            // when an exchange that is read backwards gives an empty answer (200) for a page in the middle, it reads like the 'end of the data' — without reaching the saved end a hole would stay, so nothing is written
            if r.t.iter().min() > last.as_ref() || r.t.is_empty() { return Err(format!("{f}: does not reach back to the saved end ({}) — fetched again next time", last.map_or("none".into(), stamp))) }
            r.only(|t| (a..shut).contains(&t)); Ok(r) })?;
        let new = ohlc(&p)?;
        if new.len() < old.len() { return Err(format!("{f}: fewer bars after the fetch {} → {}", old.len(), new.len())) }
        Ok(changed(&old, &new))
    }

    /// A file that is not there yet, from the first bar the exchange has. Read backwards, an empty page (200) in the middle looks like the beginning → what lies before the oldest bar is asked for once more.
    pub fn start(&self, f: &str) -> Res<()> {
        let p = self.data.join(f);
        if p.exists() { return Ok(()) }      // the funding of Binance may have come with that of another exchange
        if f.contains("_funding") {
            // before the history of another exchange begins, that of Binance is read
            let all = format!("futures/{}_funding_full.parquet", f.trim_end_matches("_funding_full.parquet").trim_end_matches("_funding.parquet").rsplit(['/', '_']).next().unwrap_or_default());
            if all != f && !self.data.join(&all).exists() { self.file(&all)?; }
            return self.file(f).map(|_| ())
        }
        let (step, get) = self.source(f)?;
        let shut = self.now.div_euclid(step) * step;
        let mut r = get(0, shut)?;
        r.only(|t| t < shut);
        let first = *r.t.iter().min().ok_or_else(|| format!("{f}: the exchange has no bars of it"))?;
        if let Some(t) = get(0, first)?.t.iter().min() { return Err(format!("{f}: the answer stopped at {}, but there are bars from {} — nothing stored, try again", stamp(first), stamp(*t))) }
        merge(&p, "open_time", &r, false).map(|_| ())
    }

    /// Asks the exchange for the bars missing in a file. holes = (first missing bar, the next one there), ms, in order. What it has is stored; returned are the spans it does not have either.
    /// The bars on both sides of a hole must be in the answer — otherwise an empty answer (200) would read as 'the exchange has none'.
    pub fn fill(&self, f: &str, holes: &[(i64, i64)]) -> Res<Vec<(i64, i64)>> {
        let ((step, get), mut left, mut none) = (self.source(f)?, holes, vec![]);
        while let Some(first) = left.first() {
            let (now, later) = left.split_at(left.iter().take_while(|h| h.1 - first.0 < 190 * step).count().max(1));      // holes close together in one page of 200
            left = later;
            let (a, b) = (first.0 - step, now[now.len() - 1].1 + step);
            let mut r = get(a, b)?;
            let have: BTreeSet<i64> = r.t.iter().copied().collect();
            if let Some(t) = now.iter().flat_map(|h| [h.0 - step, h.1]).find(|t| !have.contains(t)) { return Err(format!("{f}: asked for the bars around {}, and one that is in the file is not in the answer — nothing was learned about the hole", stamp(t))) }
            for (a, b) in now {
                for t in (*a..*b).step_by(step as usize).filter(|t| !have.contains(t)) {
                    match none.last_mut() { Some((_, z)) if *z == t => *z = t + step, _ => none.push((t, t + step)) }
                }
            }
            r.only(|t| now.iter().any(|h| (h.0..h.1).contains(&t)));
            merge(&self.data.join(f), "open_time", &r, false)?;
        }
        Ok(none)
    }

    /// Where the bars of a file come from: their interval (ms) and how to ask for [a, b) (ms).
    fn source<'b>(&'b self, f: &'b str) -> Res<(i64, Box<dyn Fn(i64, i64) -> Res<Rows> + 'b>)> {
        let x: Vec<&str> = f.strip_suffix(".parquet").ok_or_else(|| format!("{f}: not a bar file"))?.split(['/', '_']).collect();
        let base = |s: &str| s.strip_suffix("USDT").filter(|b| !b.is_empty()).map(String::from).ok_or_else(|| format!("{f}: unknown symbol"));
        let of = |tf: &str| Ok(match tf.to_lowercase().as_str() { "1h" => HOUR, "2h" => 2 * HOUR, "4h" => 4 * HOUR, "8h" => 8 * HOUR, "1d" => DAY, _ => return Err(format!("{f}: unknown interval")) });
        let (step, get): (i64, Box<dyn Fn(i64, i64) -> Res<Rows> + 'b>) = match x[..] {
            ["futures", s, tf, "fut"] => { let (s, k) = (s.to_string(), of(tf)?); (k, Box::new(move |a, b| self.binance(PERP, &s, tf, k, a, b))) }
            ["ohlcv", "OKX", c, "USDT", "SWAP", tf] if of(tf)? <= 4 * HOUR => { let k = of(tf)?; (k, Box::new(move |a, b| self.okx(c, tf, k, a, if b >= self.now.div_euclid(k) * k { i64::MAX } else { b }))) }
            ["ohlcv", "BYBIT", s, tf] if of(tf)? != 8 * HOUR => { let (c, k) = (base(s)?, of(tf)?); let iv = if k == DAY { "D".to_string() } else { (k / MIN).to_string() }; (k, Box::new(move |a, b| self.bybit(&c, &iv, k, a, b))) }
            ["ohlcv", c, "KRW", tf, "upbit"] if ![2 * HOUR, 8 * HOUR].contains(&of(tf)?) => { let k = of(tf)?; (k, Box::new(move |a, b| self.upbit(c, k / MIN, a, b))) }
            ["ohlcv", s, tf] => { base(s)?; let k = of(tf)?; (k, Box::new(move |a, b| self.binance(SPOT, s, tf, k, a, b))) }
            _ => return Err(format!("{f}: unknown source — make it from shorter bars or add a way to fetch it")),
        };
        Ok((step, get))
    }

    /// One bar file up to now: if the bar that has just closed is there and was saved after its close, leave it; otherwise from two days before the last bar (a missing file: `days` days).
    fn extend(&self, p: &Path, step: i64, days: i64, fetch: &dyn Fn(i64) -> Res<Rows>) -> Res<()> {
        let (last, closed) = (times(p, "open_time")?.last().copied(), self.now.div_euclid(step) * step);
        let saved = p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);      // 0 when the time of saving is unknown = fetch again
        if last.is_some_and(|l| l >= closed || l == closed - step && saved >= closed) { return Ok(()) }
        merge(p, "open_time", &fetch(last.map_or(self.now - days * DAY, |l| l - 2 * DAY))?, false)?;
        reached(p, "open_time", closed - step)
    }
    /// extend, and what the file then shows goes to TOLD: stored bars that changed, holes nobody asked the exchange about, a step that is no price move. The bars stay as they came.
    fn bars(&self, p: &Path, step: i64, days: i64, fetch: &dyn Fn(i64) -> Res<Rows>) -> Res<()> {
        let old = if p.exists() { ohlc(p) } else { Ok(vec![]) };
        self.extend(p, step, days, fetch)?;
        let f = p.strip_prefix(self.data).unwrap_or(p).display().to_string();
        let l = old.and_then(|old| self.odd(&f, step, &old, &ohlc(p)?)).unwrap_or_else(|e| vec![format!("could not be checked — {e}")]);
        TOLD.lock().unwrap_or_else(|e| e.into_inner()).extend(l.into_iter().map(|x| format!("{f}: {x}")));      // a list of lines is whole even after a panic elsewhere
        Ok(())
    }
    fn odd(&self, f: &str, step: i64, old: &[Bar], new: &[Bar]) -> Res<Vec<String>> {
        let (mut l, was) = (vec![], changed(old, new));
        if let Some(t) = was.first() { l.push(format!("{} stored bars differed from the exchange and were replaced, the first {} — earlier results change", was.len(), stamp(*t))) }
        let holes = unasked(self.data, f, new.windows(2).filter(|w| w[1].0 - w[0].0 > step).map(|w| (w[0].0 + step, w[1].0)).collect())?;
        if let Some(h) = holes.first() { l.push(format!("{} missing bars the exchange was never asked about, the first {}{}", holes.iter().map(|h| (h.1 - h.0) / step).sum::<i64>(), stamp(h.0), asks(f))) }
        let steps: Vec<_> = new.windows(2).filter(|w| { let (c, o) = (w[0].1[3], w[1].1[0]); !((o / c).max(c / o) <= JUMP) }).collect();
        if let Some(w) = steps.last() { l.push(format!("{} places where a bar does not go on from the one before, the last {}: closed at {}, opens at {} — another unit, or another coin's data", steps.len(), stamp(w[1].0), w[0].1[3], w[1].1[0])) }
        Ok(l)
    }
    fn spot(&self, coin: &str, iv: &str, step: i64, days: i64) -> Res<()> {
        self.bars(&self.data.join(format!("ohlcv/{coin}USDT_{iv}.parquet")), step, days, &|a| self.binance(SPOT, &format!("{coin}USDT"), iv, step, a, self.now))
    }

    /// Binance spot bars that the replay does not read but the screens do (market state on the trade screen = 1d · messenger !ask = 2h). Only files that exist are extended.
    fn shown(&self, bad: &mut Vec<String>, coin: &str, iv: &str, step: i64) {
        if !self.data.join(format!("ohlcv/{coin}USDT_{iv}.parquet")).exists() { return }
        match self.spot(coin, iv, step, 0) { Err(e) if self.gone(coin, &e) => eprintln!("{coin} {iv}: a coin delisted from spot — there are no more bars to fetch ({e})"), r => note(bad, &format!("{coin} {iv}"), r) }
    }
    /// Is the coin gone from spot? Binance gives -1121 for an unknown symbol and 200 with an empty list for one that stopped trading (XMR, 2024-02). If it could not be asked, the answer is no (= it stays a failure).
    fn gone(&self, coin: &str, why: &str) -> bool {
        why.contains("-1121") || self.ask(&format!("{SPOT}/exchangeInfo?symbol={coin}USDT")).is_ok_and(|v| v["symbols"][0]["status"] == "BREAK")
    }

    /// Settled Binance funding from the last record on (a missing file: `days` days).
    fn funding(&self, p: &Path, coin: &str, days: i64) -> Res<()> {
        let (mut r, mut cur) = (Rows::new(&["rate"]), times(p, "timestamp")?.last().map_or(self.now - days * DAY, |t| t + 1));
        r.sym = format!("{coin}USDT");
        while cur < self.now {
            let v = self.ask(&format!("{PERP}/fundingRate?symbol={coin}USDT&startTime={cur}&limit=1000"))?;
            let rows = v.as_array().ok_or_else(|| format!("{coin} funding: {v}"))?;
            for x in rows { r.push(x["fundingTime"].as_i64().ok_or("no funding time")?, &[num(&x["fundingRate"]).ok_or("no funding value")?]) }
            match r.t.last() { Some(t) if !rows.is_empty() => cur = t + 1, _ => break }
        }
        merge(p, "timestamp", &r, false).map(|_| ())
    }
    /// Funding settles at least every 8 hours — a last settlement older than that means some did not come.
    fn paid(&self, p: &Path) -> Res<()> { reached(p, "timestamp", self.now - 8 * HOUR - 10 * MIN) }
    /// Settled OKX funding (only about the last 3 months are given — a history exists only if it is gathered).
    fn okx_funding(&self, coin: &str) -> Res<()> {
        let p = self.data.join(format!("futures/OKX_{coin}USDT_funding.parquet"));
        let (last, mut r, mut after) = (times(&p, "timestamp")?.last().copied().unwrap_or(0), Rows::new(&["rate"]), String::new());
        loop {
            let v = self.ask(&format!("https://www.okx.com/api/v5/public/funding-rate-history?instId={coin}-USDT-SWAP&limit=100{after}"))?;
            let rows = okx_data(coin, &v)?;
            for x in rows { r.push(num(&x["fundingTime"]).ok_or("no funding time")? as i64, &[num(&x["realizedRate"]).or_else(|| num(&x["fundingRate"])).ok_or("no funding value")?]) }
            match r.t.last() { Some(t) if !rows.is_empty() && *t > last => after = format!("&after={t}"), _ => break }
        }
        merge(&p, "timestamp", &r, false)?;
        self.paid(&p)
    }

    /// Of the Binance 1m bars [a, b) (ms) only the missing spans — up to closed minutes. Counted again after fetching: a gap at the front (only with `whole` — otherwise it may have been listed later) or at the end is an error. Inner holes are minutes the exchange was down and are only told. Files are read over each other as in the replay: for perpetuals, minutes covered by the research sample (m73) are not fetched again.
    fn minutes(&self, perp: bool, coin: &str, a: i64, b: i64, whole: bool) -> Res<()> {
        let (sym, api, dirs) = (format!("{coin}USDT"), if perp { PERP } else { SPOT }, if perp { &["m73", "lev1m"][..] } else { &["spot1m"] });
        let files: Vec<PathBuf> = dirs.iter().map(|d| self.data.join(format!("{d}/k1m_{sym}.parquet"))).collect();
        let (a, b, p) = ((a + MIN - 1).div_euclid(MIN) * MIN, b.min(self.now.div_euclid(MIN) * MIN), files.last().unwrap());
        let edges = || -> Res<Vec<i64>> {
            let mut t = vec![a - MIN, b];
            for f in &files { t.extend(times(f, "open_time")?.into_iter().filter(|x| (a..b).contains(x))) }
            t.sort_unstable();
            Ok(t)
        };
        let edge = edges()?;
        for (k, w) in edge.windows(2).enumerate() {
            let inside = k > 0 && k + 2 < edge.len();
            // Minutes in a row are 1 minute apart. The end is b itself (that minute excluded), so one minute short is still right
            if w[1] - w[0] - MIN <= if inside { HOLE } else { 0 } || inside && w[1] < self.now - HOLE_BACK { continue }
            merge(p, "open_time", &self.binance(api, &sym, "1m", MIN, w[0] + MIN, w[1])?, true)?;
        }
        let edge = edges()?;
        for (k, w) in edge.windows(2).enumerate().filter(|(_, w)| w[1] - w[0] - MIN > HOLE) {
            let (first, last) = (k == 0, k + 2 == edge.len());
            let say = format!("{}~{} {}", stamp(w[0] + MIN), stamp(w[1]), if last { "missing at the end" } else if first { "missing at the start" } else { "missing in between" });
            if last || first && whole { return Err(say) }
            if w[1] >= self.now - HOLE_BACK { eprintln!("{sym} 1-minute bars {say} — a span the exchange does not have") }
        }
        Ok(())
    }

    /// List of Binance USDT perpetuals (listing day, state) → futures/perp_listing.json. So that the replay does not short a coin without a perpetual.
    pub fn perp_listing(&self) -> Res<Value> {
        let p = self.data.join("futures/perp_listing.json");
        if self.young(&p) { return at_engines::spec::read_json(&p) }
        let v = self.ask(&format!("{PERP}/exchangeInfo"))?;
        let m: serde_json::Map<String, Value> = v["symbols"].as_array().into_iter().flatten().filter(|x| x["quoteAsset"] == "USDT" && x["contractType"] == "PERPETUAL")
            .map(|x| Some((x["symbol"].as_str()?.to_string(), serde_json::json!({"onboard_ms": x["onboardDate"].as_i64()?, "status": x["status"].as_str()?})))).collect::<Option<_>>().ok_or("the list of perpetual listings has a row without name, listing day or status")?;
        if m.is_empty() { return Err("empty answer for the list of perpetual listings".into()) }
        std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
        crate::replace(&p, &Value::Object(m.clone()).to_string())?;
        Ok(m.into())
    }
    /// Was the file fetched within 20 hours?
    fn young(&self, p: &Path) -> bool { p.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d < Duration::from_secs(20 * 3600))) }

    /// Daily dollar/won closes from Naver (Hana Bank's posted rate) — the same source as the Korea premium in operation. From a week before the last day of the file.
    pub fn naver_fx(&self) -> Res<()> {
        let p = self.data.join("fx/NAVER_USDKRW_1d.parquet");
        if self.young(&p) { return Ok(()) }
        let (since, mut r) = (times(&p, "timestamp")?.last().map_or(0, |t| t - 7 * DAY), Rows::new(&["close"]));
        for page in 1..60 {
            let v = self.ask(&format!("https://api.stock.naver.com/marketindex/exchange/FX_USDKRW/prices?page={page}&pageSize=60"))?;
            let Some(rows) = v.as_array().filter(|x| !x.is_empty()) else { break };
            for x in rows {
                let (d, c) = (x["localTradedAt"].as_str().and_then(|d| d.get(..10)), x["closePrice"].as_str().and_then(|c| c.replace(',', "").parse().ok()));
                r.push(parse_iso(&format!("{}T00:00:00", d.ok_or("no exchange rate day")?))? / 1000, &[c.ok_or("no exchange rate value")?]);
            }
            if r.t.last().is_some_and(|t| *t <= since) { break }
        }
        merge(&p, "timestamp", &r, false)?;
        reached(&p, "timestamp", self.now - 10 * DAY)      // longer than the longest holiday without a posted rate
    }

    /// All data needed to replay that strategy over [start, now] (ms), up to now. Returns what did not come (empty = all came). One failure does not stop the rest.
    pub fn ready(&self, cfg: &Value, strategy: &str, start: i64) -> Vec<String> {
        let st = registry::find(strategy);
        let feed = st.and_then(|x| x.feed);
        let (mut bad, s) = (vec![], &cfg[st.map_or(strategy, |x| x.section())]);
        let coins = strs(&s[st.map_or("coins", |x| x.coins)]);
        if coins.is_empty() && !feed.is_some_and(Feed::listings) { return vec![format!("{strategy}: the config has no symbols")] }      // so that nothing fetched does not become 'everything fetched'
        let path = |x: String| -> PathBuf { self.data.join(x) };
        match feed {
            Some(Feed::Spot { hourly }) => {
                let regime = s["regime_coin"].as_str().map(String::from);
                for c in coins.iter().chain(regime.iter().filter(|r| !coins.contains(r))) {
                    note(&mut bad, &format!("{c} 1d"), self.spot(c, "1d", DAY, 1500));
                    if hourly { note(&mut bad, &format!("{c} 1h"), self.spot(c, "1h", HOUR, 1500)) }
                }
                for c in &coins { note(&mut bad, &format!("{c} 1-minute bars"), self.minutes(false, c, start, self.now, false)) }
            }
            // shortcut: OKX 2h bars only (the four engines now on) — add here when another exchange or interval is switched on
            Some(Feed::Okx) => for c in coins {
                note(&mut bad, &format!("{c} OKX 2h"), self.bars(&path(format!("ohlcv/OKX_{c}_USDT_SWAP_2H.parquet")), 2 * HOUR, 1500, &|a| self.okx(&c, "2H", 2 * HOUR, a, i64::MAX)));
                note(&mut bad, &format!("{c} OKX funding"), self.okx_funding(&c));
                self.shown(&mut bad, &c, "2h", 2 * HOUR);
                let small = path(format!("ohlcv/OKX_{c}_USDT_SWAP_5m.parquet"));      // the bar magnifier of the screen
                if small.exists() { note(&mut bad, &format!("{c} OKX 5m"), self.bars(&small, 5 * MIN, 0, &|a| self.okx(&c, "5m", 5 * MIN, a, i64::MAX))) }
                if !path(format!("futures/{c}USDT_funding_full.parquet")).exists() { note(&mut bad, &format!("{c} funding"), { let p = path(format!("futures/{c}USDT_funding_full.parquet")); self.funding(&p, &c, 2500).and_then(|_| self.paid(&p)) }) }      // the span before OKX's history begins
            },
            Some(Feed::Perp) => for c in &coins {
                let (sym, days) = (format!("{c}USDT"), (self.now - start) / DAY + 40);
                let closed = self.now.div_euclid(HOUR) * HOUR;
                note(&mut bad, &format!("{c} perpetual 1h"), self.bars(&path(format!("futures/{sym}_1h_fut.parquet")), HOUR, days, &|a| self.binance(PERP, &sym, "1h", HOUR, a, closed)));
                note(&mut bad, &format!("{c} funding"), { let p = path(format!("futures/{sym}_funding_full.parquet")); self.funding(&p, c, days).and_then(|_| self.paid(&p)) });
                note(&mut bad, &format!("{c} 1-minute bars"), self.minutes(true, c, start, self.now, false));
                self.shown(&mut bad, c, "1d", DAY);
            },
            #[cfg(private)]
            Some(Feed::Listings) => { let r = self.listing(s, start, &mut bad); note(&mut bad, "new listings", r) }
            Some(Feed::KrwPair) => {
                note(&mut bad, "Naver exchange rate", self.naver_fx());
                for c in &coins {
                    note(&mut bad, &format!("{c} Upbit 1h"), self.bars(&path(format!("ohlcv/{c}_KRW_1h_upbit.parquet")), HOUR, 1500, &|a| self.upbit(c, 60, a, self.now)));
                    note(&mut bad, &format!("{c} 1h"), self.spot(c, "1h", HOUR, 1500));
                    note(&mut bad, &format!("{c} funding"), { let p = path(format!("funding/{c}USDT_funding.parquet")); self.funding(&p, c, 1500).and_then(|_| self.paid(&p)) });
                    self.shown(&mut bad, c, "1d", DAY);
                }
            }
            None => bad.push(format!("{strategy}: a strategy whose replay data are unknown")),
        }
        bad
    }

    /// 1m bars of both legs for the KRW transfer spans of the Korea premium ("XRP:from s:to s,…") — the replay puts them in place of prices inside a 1h bar. If one side's answer is empty (the coin was not there then) it says so and goes on: that span runs on the 1h bar.
    pub fn kimp_windows(&self, list: &str) -> Res<()> {
        for w in list.split(',') {
            let x: Vec<&str> = w.split(':').collect();
            let at = |i: usize| x.get(i).and_then(|v| v.parse::<i64>().ok()).map(|v| v * 1000);
            let (Some(a), Some(b), true) = (at(1), at(2), x.len() == 3 && !x[0].is_empty() && x[0].bytes().all(|c| c.is_ascii_alphanumeric())) else { return Err(format!("a span is written coin:startsecond:endsecond — {w}")) };
            if a >= b { return Err(format!("the start is later than the end — {w}")) }
            let (c, b) = (x[0], b.min(self.now.div_euclid(MIN) * MIN));      // up to closed minutes
            for (name, mut r) in [(format!("{c}_KRW_1m_upbit"), self.upbit(c, 1, a, b)?), (format!("{c}USDT_1m"), self.binance(SPOT, &format!("{c}USDT"), "1m", MIN, a, b)?)] {
                r.only(|t| (a..b).contains(&t));      // Upbit gives 200 at a time, so there are too many at the front
                r.cols.truncate(4);
                if merge(&self.data.join(format!("ohlcv_kimp_1m/{name}.parquet")), "open_time", &r, false)? == 0 { eprintln!("{name} {w}: no 1-minute bars") } else if (r.t.len() as i64) < (b - a) / MIN { eprintln!("{name} {w}: only {} 1-minute bars — empty minutes run on the 1-hour bar", r.t.len()) }
            }
        }
        Ok(())
    }
}

/// Bybit too gives refusals with HTTP 200 — a retCode other than 0 is an error.
fn bybit_list<'a>(coin: &str, v: &'a Value) -> Res<&'a Vec<Value>> { v["result"]["list"].as_array().filter(|_| v["retCode"] == 0).ok_or_else(|| format!("Bybit {coin}: {v}")) }
type Spans = BTreeMap<String, Vec<(i64, i64)>>;
pub fn asked(data: &Path) -> Res<Spans> {
    let p = data.join(HOLES);
    if !p.exists() { return Ok(Spans::new()) }
    std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())).map_err(|e| format!("{}: {e}", p.display()))
}
/// Of these holes (first missing bar, next bar) those nobody has asked the exchange about.
pub fn unasked(data: &Path, f: &str, mut holes: Vec<(i64, i64)>) -> Res<Vec<(i64, i64)>> {
    let known = asked(data)?;
    holes.retain(|h| !known.get(f).is_some_and(|k| k.iter().any(|k| k.0 <= h.0 && h.1 <= k.1)));
    Ok(holes)
}
/// The command that asks about the holes of this one file. A bare `--targets` would also start every file of the coin that is not there. Empty = at-lab does not read such a file.
fn asks(f: &str) -> String {
    let x: Vec<&str> = f.strip_suffix(".parquet").unwrap_or(f).split(['/', '_']).collect();
    let (venue, market, coin, tf) = match x[..] {
        ["ohlcv", s, tf] => ("binance", "spot", s, tf), ["futures", s, tf, "fut"] => ("binance", "perp", s, tf),
        ["ohlcv", s, "KRW", tf, "upbit"] => ("upbit", "spot", s, tf), ["ohlcv", "OKX", s, "USDT", "SWAP", tf] if tf != "5m" => ("okx", "perp", s, tf),
        _ => return String::new(),
    };
    format!(" — at-lab data --fetch --venues {venue} --markets {market} --targets {} --tfs {} asks", coin.trim_end_matches("USDT"), tf.to_lowercase())
}
/// Time (ms) and open, high, low, close.
type Bar = (i64, [f64; 4]);
/// Times of the stored bars whose values are others now. The last one is left out: it may have been stored unfinished.
fn changed(old: &[Bar], new: &[Bar]) -> Vec<i64> {
    let new: BTreeMap<i64, [f64; 4]> = new.iter().copied().collect();
    let old = &old[..old.len().saturating_sub(1)];
    old.iter().filter(|(t, x)| new.get(t).is_none_or(|y| x.iter().zip(y).any(|(a, b)| !((a - b).abs() <= 1e-9 * b.abs())))).map(|x| x.0).collect()
}
/// The bars of the file, in order.
fn ohlc(p: &Path) -> Res<Vec<Bar>> {
    let mut c = read_cols(p, &["open_time", "open", "high", "low", "close"])?;
    let t = c.remove(0).i()?;
    let v: Vec<Vec<f64>> = c.into_iter().map(|x| x.f()).collect::<Res<_>>()?;
    let mut l: Vec<_> = t.iter().enumerate().map(|(i, t)| (t.div_euclid(1_000_000), [v[0][i], v[1][i], v[2][i], v[3][i]])).collect();
    l.sort_by_key(|x| x.0);
    Ok(l)
}
/// OKX gives a refusal too as HTTP 200 with an empty list — a code other than 0 is an error, not the 'end of data'.
fn okx_data<'a>(coin: &str, v: &'a Value) -> Res<&'a Vec<Value>> { v["data"].as_array().filter(|_| v["code"] == "0").ok_or_else(|| format!("OKX {coin}: {v}")) }
fn note(bad: &mut Vec<String>, what: &str, r: Res<()>) { if let Err(e) = r { bad.push(format!("{what}: {e}")) } }
fn strs(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect() }

/// The command `at-jobs replaydata <strategy> <start date>` or `replaydata kimp-windows <spans>` — data folder = AT_DATA_ROOT or data/.
pub fn main(strategy: &str, start: &str, now: f64) -> Res<()> {
    let data = PathBuf::from(std::env::var("AT_DATA_ROOT").unwrap_or_else(|_| "data".into()));
    let src = Src { data: &data, now: (now * 1000.0) as i64, get: &crate::web::get, pause: Duration::from_millis(250) };
    if strategy == "kimp-windows" { return src.kimp_windows(start) }
    let bad = src.ready(&at_runtime::yaml::config(Path::new("config.yaml"))?, strategy, parse_iso(&format!("{start}T00:00:00"))? / 1000);
    for l in TOLD.lock().unwrap_or_else(|e| e.into_inner()).drain(..) { println!("{WARN}{l}") }      // as above
    if bad.is_empty() { println!("{strategy}: replay data fetched up to now"); Ok(()) } else { Err(format!("{strategy}: not fetched — {}", bad.join(" · "))) }
}
