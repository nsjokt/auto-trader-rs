//! The quote store — same folders and same format as the old Python store.
//! Under <exchange>/<market>/<symbol>/<bar>/: day/<date>.parquet (that day's final bars) → past months become one month/<month>.parquet. Only files listed in manifest.json are read.
//! Rules: final bars are only added (another value at the same time = written to conflicts.jsonl, once per value) · a locked file is never written again · bar file first, manifest last · one writing process (.writer.lock).
use crate::{calendar as cal, gate, query, sha::sha256, venue::{Place, Stocks}};
use arrow_array::{Array, ArrayRef, Float64Array, Int64Array, RecordBatch, StringArray, UInt16Array, UInt32Array};
use at_core::fill::py_naive_str;
use at_runtime::{data::Res, store::tf_ms};
use parquet::arrow::{arrow_reader::ParquetRecordBatchReaderBuilder, ArrowWriter};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const CORRECTED: u32 = 8;
/// From the close of a bar until it is final
pub const GRACE_MS: i64 = 8_000;
const VOL_REL_TOL: f64 = 1e-3;
const RETIRE_GRACE_MS: i64 = 7 * cal::DAY_MS;

/// The stored columns. base_vol = quantity of the base asset (not contracts — volCcy for OKX futures). No quote_vol = None, not 0.
#[derive(Clone, Debug, PartialEq)]
pub struct Row { pub open_time: i64, pub open: f64, pub high: f64, pub low: f64, pub close: f64, pub base_vol: f64, pub quote_vol: Option<f64>, pub source: String, pub ingested_at: i64, pub gate_version: u16, pub flag: u32 }

#[derive(Clone, Debug, PartialEq)]
pub struct Series { pub key: String, pub step: i64, stocks: Option<Place> }

impl Series {
    pub fn new(venue: &str, market: &str, base: &str, tf: &str) -> Res<Self> {
        let key = format!("{venue}/{market}/{base}/{tf}");
        if [venue, market, base, tf].iter().any(|x| !x.starts_with(|c: char| c.is_ascii_alphanumeric()) || !x.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')) { return Err(format!("odd series name: {key}")) }
        if !["1m", "5m", "15m", "1h", "2h", "4h", "8h", "1d"].contains(&tf) { return Err(format!("unknown bar length: {key}")) }
        let stocks = Place::ALL.iter().copied().find(|p| p.stocks().is_some() && p.folder() == (venue, market));
        if market == "equity" && !stocks.is_some_and(|p| p.bar_name(tf).is_some()) { return Err(format!("{key}: stocks have daily bars of {} only", Place::ALL.iter().filter_map(|p| Some(p.stocks()?.country())).collect::<Vec<_>>().join("·"))) }
        Ok(Series { key, step: tf_ms(tf)?, stocks })
    }
    /// None = not a stock series: a bar every `step`, around the clock.
    pub(crate) fn stocks(&self) -> Option<&'static dyn Stocks> { self.stocks.and_then(Place::stocks) }
    pub fn calendar(&self) -> Option<&'static dyn cal::Calendar> { self.stocks().map(|s| s.calendar()) }
    /// When a bar that started at this time counts as final. None = no bar starts at this time.
    pub fn closed_at(&self, t: i64) -> Option<i64> {
        if !(0..4_102_444_800_000).contains(&t) { return None }      // beyond the year 2100 the calendar arithmetic overflows
        match self.calendar() { Some(c) => c.session(c.day_of(t)).filter(|x| x.0 == t).map(|x| x.1 + c.final_after()), None => (t % self.step == 0).then_some(t + self.step + GRACE_MS) }
    }
}

/// Result of append. conflicts = values unlike the stored bar, written now for the first time, rejected = bars the gate stopped (with even one, no new bar of that batch is stored), locked = bars that could not go in because their day is already locked, warn = bars stored with a jump warning.
#[derive(Debug, Default, PartialEq)]
pub struct Added { pub added: usize, pub same: usize, pub conflicts: usize, pub locked: usize, pub rejected: usize, pub why: String, pub warn: Vec<i64> }

fn at(p: &Path) -> impl Fn(&dyn std::fmt::Display) -> String + '_ { move |e| format!("{}: {e}", p.display()) }

/// tmp → fsync → rename → fsync of the folder → read back and compare. A failure before the rename leaves the old file as it was.
pub(crate) fn put(p: &Path, data: &[u8]) -> Res<()> {
    let tmp = PathBuf::from(format!("{}.tmp", p.display()));
    let dir = p.parent().ok_or("no folder")?;
    let go = || -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        std::fs::rename(&tmp, p)?;
        std::fs::File::open(dir)?.sync_all()?;      // so that after a power cut the bar file is never behind the manifest
        if std::fs::read(p)? != data { return Err(std::io::Error::other("what was read back is not what was written")) }
        Ok(())
    };
    go().map_err(|e| { let _ = std::fs::remove_file(&tmp); at(p)(&e) })      // a leftover temp file is overwritten by the next write
}

/// The shape pandas used to write (snappy, every column may be null).
pub(crate) fn parquet(cols: Vec<(&str, ArrayRef)>) -> Res<Vec<u8>> {
    let b = RecordBatch::try_from_iter_with_nullable(cols.into_iter().map(|(n, a)| (n, a, true))).map_err(|e| e.to_string())?;
    let p = parquet::file::properties::WriterProperties::builder().set_compression(parquet::basic::Compression::SNAPPY).build();
    let mut w = ArrowWriter::try_new(vec![], b.schema(), Some(p)).map_err(|e| e.to_string())?;
    w.write(&b).map_err(|e| e.to_string())?;
    w.into_inner().map_err(|e| e.to_string())
}

fn encode(rows: &[Row]) -> Res<Vec<u8>> {
    let f = |g: fn(&Row) -> f64| -> ArrayRef { Arc::new(Float64Array::from_iter_values(rows.iter().map(g))) };
    let i = |g: fn(&Row) -> i64| -> ArrayRef { Arc::new(Int64Array::from_iter_values(rows.iter().map(g))) };
    parquet(vec![
        ("open_time", i(|r| r.open_time)), ("open", f(|r| r.open)), ("high", f(|r| r.high)), ("low", f(|r| r.low)), ("close", f(|r| r.close)), ("base_vol", f(|r| r.base_vol)),
        ("quote_vol", Arc::new(rows.iter().map(|r| r.quote_vol).collect::<Float64Array>())), ("source", Arc::new(StringArray::from_iter_values(rows.iter().map(|r| &r.source)))),
        ("ingested_at", i(|r| r.ingested_at)), ("gate_version", Arc::new(UInt16Array::from_iter_values(rows.iter().map(|r| r.gate_version)))), ("flag", Arc::new(UInt32Array::from_iter_values(rows.iter().map(|r| r.flag)))),
    ])
}

pub fn read_file(p: &Path) -> Res<Vec<Row>> {
    let e = at(p);
    let mut out = vec![];
    let f = std::fs::File::open(p).map_err(|x| e(&x))?;
    for b in ParquetRecordBatchReaderBuilder::try_new(f).and_then(|b| b.build()).map_err(|x| e(&x))? {
        let b = b.map_err(|x| e(&x))?;
        fn col<'a, T: 'static>(b: &'a RecordBatch, n: &str, null_ok: bool) -> Option<&'a T> { b.column_by_name(n).filter(|a| null_ok || a.null_count() == 0)?.as_any().downcast_ref() }
        let bad = |n: &str| e(&format!("the column {n} is missing, empty or of another type"));
        let f = |n: &str| col::<Float64Array>(&b, n, false).ok_or_else(|| bad(n));
        let i = |n: &str| col::<Int64Array>(&b, n, false).ok_or_else(|| bad(n));
        let (t, o, h, l, c, v, ing) = (i("open_time")?, f("open")?, f("high")?, f("low")?, f("close")?, f("base_vol")?, i("ingested_at")?);
        let q = col::<Float64Array>(&b, "quote_vol", true).ok_or_else(|| bad("quote_vol"))?;
        let src = col::<StringArray>(&b, "source", false).ok_or_else(|| bad("source"))?;
        let (g, fl) = (col::<UInt16Array>(&b, "gate_version", false).ok_or_else(|| bad("gate_version"))?, col::<UInt32Array>(&b, "flag", false).ok_or_else(|| bad("flag"))?);
        out.extend((0..b.num_rows()).map(|k| Row {
            open_time: t.value(k), open: o.value(k), high: h.value(k), low: l.value(k), close: c.value(k), base_vol: v.value(k), quote_vol: q.is_valid(k).then(|| q.value(k)),
            source: src.value(k).into(), ingested_at: ing.value(k), gate_version: g.value(k), flag: fl.value(k),
        }));
    }
    Ok(out)
}

fn day_of(ms: i64) -> String { py_naive_str(ms * 1000)[..10].into() }
/// "day/2026-12-25.parquet" → "2026-12-25", "month/2026-11.parquet" → "2026-11"
fn period(rel: &str) -> &str { rel.rsplit('/').next().unwrap_or(rel).trim_end_matches(".parquet") }
fn day_file(day: &str) -> String { format!("day/{day}.parquet") }
fn files(m: &Value) -> impl Iterator<Item = (&String, &Value)> { m["files"].as_object().into_iter().flatten() }
fn actions_file(s: &Series) -> String { format!("actions/{}.jsonl", s.key.replace('/', "_")) }
fn locked(m: &Value, rel: &str) -> bool { m["files"][rel]["locked"] == true }

/// Is it the same bar received again: prices differ by ≤ 1 tick (with room for floating point — 100.01 − 100 is a little more than 0.01), volume by ≤ 0.1 %.
fn same_bar(a: &Row, b: &Row, tick: f64) -> bool {
    let px = |r: &Row| [r.open, r.high, r.low, r.close];
    px(a).iter().zip(px(b)).all(|(x, y)| (x - y).abs() <= tick.max(1e-12) * (1.0 + 1e-6)) && (a.base_vol - b.base_vol).abs() <= VOL_REL_TOL * a.base_vol.abs().max(b.base_vol.abs()).max(1e-12)
}

#[derive(Clone)]
pub struct Store { pub root: PathBuf }
/// The only hand that writes to the store — it exists only while the lock is held. When the process dies the OS releases the lock (a leftover .writer.lock file is not a lock).
pub struct Writer { store: Store, lock: std::fs::File }
/// Freed by hand: closing the file is not enough while a program just started by another thread still has its copy of it.
impl Drop for Writer { fn drop(&mut self) { if let Err(e) = self.lock.unlock() { eprintln!("could not free the lock of the store {} (freed when the file is closed): {e}", self.store.root.display()) } } }
impl std::ops::Deref for Writer { type Target = Store; fn deref(&self) -> &Store { &self.store } }

impl Store {
    pub fn writer(&self) -> Res<Writer> {
        std::fs::create_dir_all(&self.root).map_err(|e| at(&self.root)(&e))?;
        let p = self.root.join(".writer.lock");
        let f = std::fs::OpenOptions::new().create(true).append(true).open(&p).map_err(|e| at(&p)(&e))?;
        f.try_lock().map_err(|e| format!("another process is writing to the store: {} ({e})", self.root.display()))?;      // flock — the same lock as Python's fcntl.flock
        Ok(Writer { store: self.clone(), lock: f })
    }

    fn path(&self, s: &Series, rel: &str) -> PathBuf { self.root.join(&s.key).join(rel) }
    fn manifest(&self, s: &Series) -> Res<Value> {
        let p = self.path(s, "manifest.json");
        match std::fs::read(&p) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| at(&p)(&e)).and_then(|m: Value| if m["files"].is_object() { Ok(m) } else { Err(at(&p)(&"no files")) }),      // taken for an empty store and written anew, every bar in it would be lost
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({"generation": 0, "files": {}, "retired": {}})),
            Err(e) => Err(at(&p)(&e)),
        }
    }
    /// The lines of an append-only file. A line cut off in the middle is skipped — nobody was ever told it was written, and one such line must not block reading every series. Being unable to read the file is an error.
    pub fn lines(&self, name: &str) -> Res<Vec<Value>> {
        let p = self.root.join(name);
        let t = match std::fs::read(&p) { Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]), t => t.map_err(|e| at(&p)(&e))? };
        Ok(String::from_utf8_lossy(&t).split('\n').filter_map(|l| serde_json::from_str(l).ok()).collect())
    }

    /// The last stored bar (reads the last file only) — where to fetch from next.
    pub fn last(&self, s: &Series) -> Res<Option<Row>> {
        let m = self.manifest(s)?;
        let Some((rel, _)) = files(&m).max_by_key(|(k, _)| period(k)) else { return Ok(None) };
        Ok(read_file(&self.path(s, rel))?.into_iter().max_by_key(|r| r.open_time))
    }

    /// The whole series, by time, with corrections applied.
    pub fn read(&self, s: &Series) -> Res<Vec<Row>> {
        let m = self.manifest(s)?;
        let mut rows = vec![];
        for (rel, _) in files(&m) { rows.extend(read_file(&self.path(s, rel))?) }
        rows.sort_by_key(|r| r.open_time);
        if let Some(w) = rows.windows(2).find(|w| w[0].open_time == w[1].open_time) { return Err(format!("{}: the same bar twice {}", s.key, w[0].open_time)) }
        let mut fix: Vec<Value> = self.lines("corrections.jsonl")?.into_iter().filter(|c| c["series"] == s.key.as_str()).collect();
        if fix.is_empty() { return Ok(rows) }
        fix.sort_by_key(|c| c["recorded_at"].as_i64());
        let mut by: BTreeMap<i64, Row> = rows.into_iter().map(|r| (r.open_time, r)).collect();
        for c in fix {
            let t = c["open_time"].as_i64().ok_or_else(|| format!("{}: a correction record has no time", s.key))?;
            if c["op"] == "TOMBSTONE" { by.remove(&t); continue }
            let old = by.get(&t);
            let f = |k: &str, o: fn(&Row) -> f64| c["row"][k].as_f64().or(old.map(o)).ok_or_else(|| format!("{} {t}: the bar a correction adds has no {k}", s.key));
            let r = Row {
                open_time: t, open: f("open", |r| r.open)?, high: f("high", |r| r.high)?, low: f("low", |r| r.low)?, close: f("close", |r| r.close)?, base_vol: f("base_vol", |r| r.base_vol)?,
                quote_vol: c["row"]["quote_vol"].as_f64().or(old.and_then(|r| r.quote_vol)), source: c["row"]["source"].as_str().map(String::from).or(old.map(|r| r.source.clone())).unwrap_or_default(),
                ingested_at: c["row"]["ingested_at"].as_i64().or(c["recorded_at"].as_i64()).ok_or_else(|| format!("{}: a correction record has no time of recording", s.key))?,
                gate_version: old.map_or(gate::GATE_VERSION, |r| r.gate_version), flag: c["row"]["flag"].as_u64().map_or(old.map_or(0, |r| r.flag), |x| x as u32) | CORRECTED,
            };
            by.insert(t, r);
        }
        Ok(by.into_values().collect())
    }

    /// Dividend and split records (stocks only) as they were written, with the time of writing. A dividend is in the shares of that time.
    fn recorded(&self, s: &Series) -> Res<Vec<(query::Action, i64)>> {
        let bad = |v: &Value| format!("{}: odd dividend or split record {v}", s.key);
        let (n, t) = (|v: &Value, k: &str| v[k].as_f64().ok_or_else(|| bad(v)), |v: &Value, k: &str| v[k].as_i64().ok_or_else(|| bad(v)));
        self.lines(&actions_file(s))?.iter().map(|v| Ok((query::Action { open_time: t(v, "open_time")?, dividend: n(v, "dividend")?, split: n(v, "split")? }, t(v, "recorded_at")?))).collect()
    }
    /// Dividends and splits, each dividend in the shares of its own day like the raw prices: the source had already divided it by every split between that day and the time it was written.
    pub fn actions(&self, s: &Series) -> Res<Vec<query::Action>> {
        let l = self.recorded(s)?;
        let since = |day: i64, at: i64| l.iter().map(|x| &x.0).filter(|x| x.split > 0.0 && x.open_time > day && x.open_time <= at).map(|x| x.split).product::<f64>();
        Ok(l.iter().map(|(a, at)| query::Action { dividend: a.dividend * since(a.open_time, *at), ..a.clone() }).collect())
    }

    /// Jump bars a person has confirmed as real. If this cannot be read, those bars are just quarantined again.
    pub fn approved(&self, s: &Series) -> BTreeSet<i64> {
        self.readable("approved_outliers.jsonl", s).iter().filter_map(|v| v["open_time"].as_i64()).collect()
    }
    fn readable(&self, name: &str, s: &Series) -> Vec<Value> { self.lines(name).unwrap_or_else(|e| { eprintln!("{e}"); vec![] }).into_iter().filter(|v| v["series"] == s.key.as_str()).collect() }
}

impl Writer {
    fn commit(&mut self, s: &Series, mut m: Value) -> Res<()> {
        m["generation"] = (m["generation"].as_i64().unwrap_or(0) + 1).into();
        put(&self.path(s, "manifest.json"), &serde_json::to_vec_pretty(&m).map_err(|e| e.to_string())?)
    }

    /// Appends one line. If it cannot be written whole (disk full), what was written is undone; after a cut-off line it starts on a new line.
    pub(crate) fn log(&mut self, name: &str, v: &Value) -> Res<()> {
        let p = self.root.join(name);
        let go = || -> std::io::Result<()> {
            if let Some(d) = p.parent() { std::fs::create_dir_all(d)? }
            let mut f = std::fs::OpenOptions::new().create(true).read(true).append(true).open(&p)?;
            let (n, mut end) = (f.metadata()?.len(), [b'\n']);
            if n > 0 { f.seek(SeekFrom::End(-1))?; f.read_exact(&mut end)? }
            f.write_all(format!("{}{v}\n", if end == [b'\n'] { "" } else { "\n" }).as_bytes()).and_then(|_| f.sync_all()).inspect_err(|_| { let _ = f.set_len(n); })      // even if this cannot be undone, the next line starts on a new line
        };
        go().map_err(|e| at(&p)(&e))
    }

    /// Adds final bars. tick = price step (to see whether a bar received again is the same), now_ms = exchange time.
    pub fn append(&mut self, s: &Series, mut new: Vec<Row>, tick: f64, now_ms: i64) -> Res<Added> {
        let mut out = Added::default();
        new.sort_by_key(|r| r.open_time);
        if new.windows(2).any(|w| w[0].open_time == w[1].open_time) { return Err(format!("{}: two bars of the same time at once", s.key)) }
        let mut m = self.manifest(s)?;
        let days: BTreeSet<String> = new.iter().map(|r| day_of(r.open_time)).collect();
        let mut have: BTreeMap<i64, Row> = BTreeMap::new();
        for (rel, _) in files(&m).filter(|(k, _)| days.iter().any(|d| d.starts_with(period(k)))) { have.extend(read_file(&self.path(s, rel))?.into_iter().map(|r| (r.open_time, r))) }
        let (mut fresh, mut told) = (BTreeSet::new(), None);
        for r in &new {
            let d = day_of(r.open_time);
            if let Some(o) = have.get(&r.open_time) {
                if same_bar(o, r, tick) { out.same += 1; continue }
                let px = |r: &Row| json!([r.open, r.high, r.low, r.close, r.base_vol]);
                // Unlike the old Python on purpose: a conflict with the same value for the same bar is written and counted once — every hourly re-check added the same lines, and 874 lines held only 13 different bars (12-26)
                let told = told.get_or_insert_with(|| self.readable("conflicts.jsonl", s));
                if told.iter().any(|c| c["open_time"] == r.open_time && c["incoming"] == px(r)) { continue }
                out.conflicts += 1;
                self.log("conflicts.jsonl", &json!({"series": s.key, "open_time": r.open_time, "stored": px(o), "incoming": px(r), "at": now_ms}))?;
            } else if locked(&m, &day_file(&d)) || locked(&m, &format!("month/{}.parquet", &d[..7])) { out.locked += 1 } else { fresh.insert(r.open_time); }
        }
        let (Some(a), Some(b)) = (fresh.first().map(|t| day_of(*t)), fresh.last().map(|t| day_of(*t))) else { return Ok(out) };

        // Jumps are judged against the stored neighbours: read the files between the new bars and also the ones just before and after
        let mut near: Vec<&String> = files(&m).map(|(k, _)| k).filter(|k| (a.as_str()..=b.as_str()).contains(&period(k))).collect();
        near.extend(files(&m).map(|(k, _)| k).filter(|k| period(k) < a.as_str()).max_by_key(|k| period(k)));
        near.extend(files(&m).map(|(k, _)| k).filter(|k| period(k) > b.as_str()).min_by_key(|k| period(k)));
        for rel in near.into_iter().filter(|k| !days.iter().any(|d| d.starts_with(period(k)))) { have.extend(read_file(&self.path(s, rel))?.into_iter().map(|r| (r.open_time, r))) }
        let mut seq: Vec<Row> = have.values().cloned().chain(new.into_iter().filter(|r| fresh.contains(&r.open_time))).collect();
        seq.sort_by_key(|r| r.open_time);
        let seen = query::adjust(&seq, &self.actions(s)?, false);      // stocks are raw prices, so the close drops on a split day — jumps are looked for with splits taken out (raw prices are stored)
        let v = gate::check(s, &seq, &seen, &|t| fresh.contains(&t), now_ms);
        if !v.bad.is_empty() || !v.jumps.is_empty() && !v.jumps.iter().all(|t| self.approved(s).contains(t)) {
            let jumps = v.jumps.iter().map(|t| format!("{} sudden jump", py_naive_str(t * 1000)));
            (out.rejected, out.why) = (fresh.len(), format!("did not pass the gate {}", v.bad.iter().cloned().chain(jumps).take(3).collect::<Vec<_>>().join(", ")));
            return Ok(out);
        }
        seq.retain(|r| fresh.contains(&r.open_time));
        for r in &mut seq { r.gate_version = gate::GATE_VERSION; if v.warn.contains(&r.open_time) { r.flag |= gate::OUTLIER_WARN } }
        for part in seq.chunk_by(|a, b| day_of(a.open_time) == day_of(b.open_time)) {
            let day = day_of(part[0].open_time);
            // A file not in the manifest = left by a crash after writing the bars and before changing the manifest — written anew, not appended to (it is not in `have` either)
            let mut rows: Vec<Row> = have.values().filter(|r| day_of(r.open_time) == day).chain(part).cloned().collect();
            rows.sort_by_key(|r| r.open_time);
            self.put_rows(s, &mut m, &day_file(&day), &rows, false)?;
            out.added += part.len();
        }
        self.commit(s, m)?;
        out.warn = v.warn;
        Ok(out)
    }

    fn put_rows(&mut self, s: &Series, m: &mut Value, rel: &str, rows: &[Row], locked: bool) -> Res<()> {
        let b = encode(rows)?;
        put(&self.path(s, rel), &b)?;
        m["files"][rel] = json!({"rows": rows.len(), "sha256": sha256(&b), "locked": locked});
        Ok(())
    }

    /// When an open day file differs from the manifest (crash between writing the bars and the manifest), the manifest is fitted to the file only if it holds a whole day. Returns whether it was.
    fn adopt(&mut self, s: &Series, m: &mut Value, rel: &str) -> Res<bool> {
        let p = self.path(s, rel);
        let sha = sha256(&std::fs::read(&p).map_err(|e| at(&p)(&e))?);
        if m["files"][rel]["sha256"] == sha.as_str() { return Ok(false) }
        let t: Vec<i64> = read_file(&p)?.iter().map(|r| r.open_time).collect();
        if t.is_empty() || t.iter().any(|t| day_of(*t) != period(rel)) || t.iter().collect::<BTreeSet<_>>().len() != t.len() { return Err(format!("{}: differs from the manifest and is not a whole day either", p.display())) }
        self.log("repairs.jsonl", &json!({"series": s.key, "file": rel, "rows_manifest": m["files"][rel]["rows"], "rows_file": t.len(), "at": wall_ms()}))?;
        (m["files"][rel]["rows"], m["files"][rel]["sha256"]) = (t.len().into(), sha.into());
        Ok(true)
    }

    /// Once per series at the start (tidies up after a crash in a write). A missing or broken open day file is taken off the list together with the open days after it — the last stored bar moves back and collection fetches again from there. A file that is there but cannot be read now (permission, too many open files) is an error, not a broken file. Locked files are not touched. Returns the number of files repaired.
    pub fn recover(&mut self, s: &Series) -> Res<usize> {
        let (mut m, mut n, mut from) = (self.manifest(s)?, 0, None);
        let open: Vec<String> = files(&m).filter(|(_, v)| v["locked"] != true).map(|(k, _)| k.clone()).collect();
        for rel in open {
            let p = self.path(s, &rel);
            match std::fs::File::open(&p) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(at(&p)(&e)), _ => {} }
            let r = match &from { None => self.adopt(s, &mut m, &rel), Some(d) => Err(format!("fetching again from the day before ({d})")) };
            match r {
                Ok(fixed) => n += fixed as usize,
                Err(e) => {
                    from.get_or_insert(period(&rel).to_string());
                    self.log("repairs.jsonl", &json!({"series": s.key, "file": rel, "rows_manifest": m["files"][&rel]["rows"], "dropped": e, "at": wall_ms()}))?;
                    let _ = std::fs::rename(&p, format!("{}.bad", p.display()));      // a copy to look into — it is already off the list (the file may not have existed)
                    m["files"].as_object_mut().map(|f| f.remove(&rel));
                    n += 1;
                }
            }
        }
        if n > 0 { self.commit(s, m)? }
        Ok(n)
    }

    /// Locks many days with one write of the manifest. Returns how many are newly locked.
    pub fn lock_days(&mut self, s: &Series, days: &[String]) -> Res<usize> {
        let (mut m, mut n) = (self.manifest(s)?, 0);
        for rel in days.iter().map(|d| day_file(d)) {
            if m["files"][&rel]["locked"] != false { continue }
            self.adopt(s, &mut m, &rel)?;
            m["files"][&rel]["locked"] = true.into();
            n += 1;
        }
        if n > 0 { self.commit(s, m)? }
        Ok(n)
    }

    /// Turns the day files of a past month (all locked) into one month file. gc deletes the old day files after 7 days. Returns the number of bars.
    pub fn compact_month(&mut self, s: &Series, month: &str, now_ms: i64) -> Res<usize> {
        let mut m = self.manifest(s)?;
        let days: Vec<(String, Value)> = files(&m).filter(|(k, _)| k.starts_with(&format!("day/{month}-"))).map(|(k, v)| (k.clone(), v.clone())).collect();
        if days.is_empty() { return Ok(0) }
        if days.iter().any(|(_, v)| v["locked"] != true) { return Err(format!("{} {month}: has days that are not locked, cannot be merged", s.key)) }
        let mut rows = vec![];
        for (rel, v) in &days {
            let r = read_file(&self.path(s, rel))?;
            if v["rows"] != r.len() { return Err(format!("{} {rel}: the number of bars differs from the manifest", s.key)) }
            rows.extend(r);
        }
        rows.sort_by_key(|r| r.open_time);
        if rows.windows(2).any(|w| w[0].open_time == w[1].open_time) { return Err(format!("{} {month}: the same bar twice", s.key)) }
        self.put_rows(s, &mut m, &format!("month/{month}.parquet"), &rows, true)?;
        for (rel, _) in &days {
            m["files"].as_object_mut().map(|f| f.remove(rel));
            m["retired"][rel] = (now_ms + RETIRE_GRACE_MS).into();
        }
        self.commit(s, m)?;
        Ok(rows.len())
    }

    /// Deletes old day files after 7 days. Returns how many.
    pub fn gc(&mut self, s: &Series, now_ms: i64) -> Res<usize> {
        let mut m = self.manifest(s)?;
        let due: Vec<String> = m["retired"].as_object().into_iter().flatten().filter(|(_, t)| t.as_i64().is_some_and(|t| now_ms >= t)).map(|(k, _)| k.clone()).collect();
        for rel in &due {
            let p = self.path(s, rel);
            match std::fs::remove_file(&p) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(at(&p)(&e)), _ => {} }
            m["retired"].as_object_mut().map(|r| r.remove(rel));
        }
        if !due.is_empty() { self.commit(s, m)? }
        Ok(due.len())
    }

    /// Locks the days and merges the months that collection has passed. Measured by the close of the last stored bar, not by the calendar date — so that a delay or restart across midnight never keeps the rest of that day's bars out. Returns the number of months merged.
    pub fn settle(&mut self, s: &Series, now_ms: i64) -> Res<usize> {
        let Some(last) = self.last(s)? else { return Ok(0) };
        let day = day_of(now_ms.min(last.open_time + s.step));
        let m = self.manifest(s)?;
        let past: Vec<String> = files(&m).filter(|(k, _)| k.starts_with("day/") && period(k) < day.as_str()).map(|(k, _)| period(k).to_string()).collect();
        self.lock_days(s, &past)?;
        let months: BTreeSet<&str> = past.iter().map(|d| &d[..7]).filter(|m| *m < &day[..7]).collect();
        for m in &months { self.compact_month(s, m, now_ms)?; }
        Ok(months.len())
    }

    /// Dividend and split records are only added, one of a kind per day (shortcut: an amount the source corrects later is not taken over, and a line in the log says so; correct it by hand if it ever matters). Written before the bars — so that the split day's bar is not stopped as a jump. Returns how many are new.
    pub fn add_actions(&mut self, s: &Series, acts: &[query::Action], now_ms: i64) -> Res<usize> {
        let have = self.recorded(s)?;
        let unit = |day: i64, l: &mut dyn Iterator<Item = &query::Action>| l.filter(|x| x.split > 0.0 && x.open_time > day).map(|x| x.split).product::<f64>();
        let new: Vec<_> = acts.iter().filter(|a| {
            let Some((old, at)) = have.iter().find(|x| x.0.open_time == a.open_time && (x.0.dividend > 0.0) >= (a.dividend > 0.0) && (x.0.split > 0.0) >= (a.split > 0.0)) else { return true };
            // the amount shrinks with every split after it, that is no other amount
            let was = old.dividend / unit(old.open_time, &mut have.iter().filter(|x| x.0.open_time > *at).map(|x| &x.0));
            if (was - a.dividend).abs() > 0.005 * was { eprintln!("{}: the source now gives the dividend of {} as {} instead of {was} — the first stays", s.key, day_of(a.open_time), a.dividend) }
            false
        }).collect();
        for a in &new { self.log(&actions_file(s), &json!({"open_time": a.open_time, "dividend": a.dividend, "split": a.split, "recorded_at": now_ms}))? }
        Ok(new.len())
    }

    /// Records a correction (the stored file stays; it is applied when reading). row = only the columns to change, None = as if that bar did not exist.
    pub fn correct(&mut self, s: &Series, open_time: i64, row: Option<Map<String, Value>>, reason: &str, evidence: &str) -> Res<()> {
        if reason.is_empty() { return Err("the correction gives no reason".into()) }
        self.log("corrections.jsonl", &json!({"series": s.key, "open_time": open_time, "op": if row.is_some() { "UPSERT" } else { "TOMBSTONE" }, "row": row, "recorded_at": wall_ms(), "reason": reason, "evidence_sha256": sha256(evidence.as_bytes())}))
    }

    /// A person confirms that one quarantined jump bar is real — the next append stores it with a warning mark.
    pub fn approve(&mut self, s: &Series, open_time: i64, reason: &str) -> Res<()> {
        if s.closed_at(open_time).is_none() { return Err(format!("{}: {open_time} is not the start of a bar", s.key)) }
        if self.approved(s).contains(&open_time) { return Ok(()) }
        self.log("approved_outliers.jsonl", &json!({"series": s.key, "open_time": open_time, "reason": reason, "recorded_at": wall_ms()}))
    }
}

pub fn wall_ms() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64) }
