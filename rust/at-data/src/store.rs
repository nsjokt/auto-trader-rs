//! 시세 저장소 — core/marketdata/store.py 와 같은 폴더·같은 형식을 번갈아 쓸 수 있다.
//! <거래소>/<시장>/<종목>/<봉>/ 아래 day/날.parquet(그날 확정 봉) → 지난달은 month/달.parquet 하나로. manifest.json 에 적힌 파일만 읽는다.
//! 규칙: 확정 봉은 더하기만(같은 시각에 다른 값 = conflicts.jsonl 에 값마다 한 번 적기만) · 잠긴 파일은 다시 쓰지 않는다 · 봉 파일 먼저, manifest 는 마지막 · 쓰는 프로세스는 하나(.writer.lock).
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
/// 봉 마감 뒤 확정까지(spec.GRACE_S)
pub const GRACE_MS: i64 = 8_000;
const VOL_REL_TOL: f64 = 1e-3;
const RETIRE_GRACE_MS: i64 = 7 * cal::DAY_MS;

/// 저장 열(spec.COLUMNS). base_vol = 기초 자산 수량(계약 수가 아니다 — OKX 선물은 volCcy). quote_vol 없음 = None, 0 이 아니다.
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
    pub(crate) fn calendar(&self) -> Option<&'static dyn cal::Calendar> { self.stocks().map(|s| s.calendar()) }
    /// 이 시각에 시작한 봉을 확정으로 보는 시각. None = 봉이 시작하는 시각이 아님.
    pub fn closed_at(&self, t: i64) -> Option<i64> {
        if !(0..4_102_444_800_000).contains(&t) { return None }      // 2100년 밖은 달력 계산이 넘친다
        match self.calendar() { Some(c) => c.session(c.day_of(t)).filter(|x| x.0 == t).map(|x| x.1 + c.final_after()), None => (t % self.step == 0).then_some(t + self.step + GRACE_MS) }
    }
}

/// append 의 결과. conflicts = 저장된 봉과 다른 값 가운데 이번에 처음 적은 것, rejected = 관문이 막은 봉(하나라도 있으면 그 묶음의 새 봉을 하나도 저장하지 않는다), locked = 이미 잠긴 날이라 못 넣은 봉, warn = 급변 경고 표시를 달고 저장한 봉.
#[derive(Debug, Default, PartialEq)]
pub struct Added { pub added: usize, pub same: usize, pub conflicts: usize, pub locked: usize, pub rejected: usize, pub why: String, pub warn: Vec<i64> }

fn at(p: &Path) -> impl Fn(&dyn std::fmt::Display) -> String + '_ { move |e| format!("{}: {e}", p.display()) }

/// tmp → fsync → 이름 바꾸기 → 폴더 fsync → 되읽어 견줌. 이름을 바꾸기 전의 실패는 옛 파일이 그대로다.
pub(crate) fn put(p: &Path, data: &[u8]) -> Res<()> {
    let tmp = PathBuf::from(format!("{}.tmp", p.display()));
    let dir = p.parent().ok_or("no folder")?;
    let go = || -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        std::fs::rename(&tmp, p)?;
        std::fs::File::open(dir)?.sync_all()?;      // 전원이 나가도 봉 파일이 manifest 보다 늦게 남지 않게
        if std::fs::read(p)? != data { return Err(std::io::Error::other("what was read back is not what was written")) }
        Ok(())
    };
    go().map_err(|e| { let _ = std::fs::remove_file(&tmp); at(p)(&e) })      // 남은 임시 파일은 다음 쓰기가 덮는다
}

/// pandas 가 쓰던 것과 같은 모양(snappy, 모든 열 null 허용).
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

/// 같은 봉을 다시 받은 것인가: 가격 차 ≤ 1틱(소수 표현 오차 포함 — 100.01 − 100 은 0.01 보다 조금 크다), 거래량 차 ≤ 0.1%.
fn same_bar(a: &Row, b: &Row, tick: f64) -> bool {
    let px = |r: &Row| [r.open, r.high, r.low, r.close];
    px(a).iter().zip(px(b)).all(|(x, y)| (x - y).abs() <= tick.max(1e-12) * (1.0 + 1e-6)) && (a.base_vol - b.base_vol).abs() <= VOL_REL_TOL * a.base_vol.abs().max(b.base_vol.abs()).max(1e-12)
}

#[derive(Clone)]
pub struct Store { pub root: PathBuf }
/// 저장소에 쓰는 유일한 손 — 잠금을 쥔 동안만 있다. 프로세스가 죽으면 운영체제가 잠금을 푼다(.writer.lock 파일이 남는 것은 잠금이 아니다).
pub struct Writer { store: Store, _lock: std::fs::File }
impl std::ops::Deref for Writer { type Target = Store; fn deref(&self) -> &Store { &self.store } }

impl Store {
    pub fn writer(&self) -> Res<Writer> {
        std::fs::create_dir_all(&self.root).map_err(|e| at(&self.root)(&e))?;
        let p = self.root.join(".writer.lock");
        let f = std::fs::OpenOptions::new().create(true).append(true).open(&p).map_err(|e| at(&p)(&e))?;
        f.try_lock().map_err(|e| format!("another process is writing to the store: {} ({e})", self.root.display()))?;      // flock — the same lock as Python's fcntl.flock
        Ok(Writer { store: self.clone(), _lock: f })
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
    /// 덧붙이기 파일의 줄들. 쓰다 끊긴 줄은 건너뛴다 — 적었다고 답한 적 없는 기록이고, 그 한 줄로 모든 시리즈의 읽기가 막히면 안 된다. 파일을 못 읽는 것은 오류.
    pub fn lines(&self, name: &str) -> Res<Vec<Value>> {
        let p = self.root.join(name);
        let t = match std::fs::read(&p) { Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]), t => t.map_err(|e| at(&p)(&e))? };
        Ok(String::from_utf8_lossy(&t).split('\n').filter_map(|l| serde_json::from_str(l).ok()).collect())
    }

    /// 저장된 마지막 봉(마지막 파일만 읽는다) — 다음에 받을 자리.
    pub fn last(&self, s: &Series) -> Res<Option<Row>> {
        let m = self.manifest(s)?;
        let Some((rel, _)) = files(&m).max_by_key(|(k, _)| period(k)) else { return Ok(None) };
        Ok(read_file(&self.path(s, rel))?.into_iter().max_by_key(|r| r.open_time))
    }

    /// 시리즈 전체, 시각순, 정정 반영.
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

    /// 배당·분할 기록(주식만 있다).
    pub fn actions(&self, s: &Series) -> Res<Vec<query::Action>> {
        let n = |v: &Value, k: &str| v[k].as_f64().ok_or_else(|| format!("{}: odd dividend or split record {v}", s.key));
        self.lines(&actions_file(s))?.iter().map(|v| Ok(query::Action { open_time: v["open_time"].as_i64().ok_or_else(|| format!("{}: odd dividend or split record {v}", s.key))?, dividend: n(v, "dividend")?, split: n(v, "split")? })).collect()
    }

    /// 사람이 진짜라고 확인한 급변 봉. 못 읽으면 그 봉만 다시 격리된다.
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

    /// 한 줄 덧붙이기. 다 못 쓰면(디스크 가득) 쓴 만큼 되돌린다, 앞에 끊긴 줄이 있으면 새 줄에서 시작한다.
    pub(crate) fn log(&mut self, name: &str, v: &Value) -> Res<()> {
        let p = self.root.join(name);
        let go = || -> std::io::Result<()> {
            if let Some(d) = p.parent() { std::fs::create_dir_all(d)? }
            let mut f = std::fs::OpenOptions::new().create(true).read(true).append(true).open(&p)?;
            let (n, mut end) = (f.metadata()?.len(), [b'\n']);
            if n > 0 { f.seek(SeekFrom::End(-1))?; f.read_exact(&mut end)? }
            f.write_all(format!("{}{v}\n", if end == [b'\n'] { "" } else { "\n" }).as_bytes()).and_then(|_| f.sync_all()).inspect_err(|_| { let _ = f.set_len(n); })      // 못 되돌려도 다음 줄은 새 줄에서 시작한다
        };
        go().map_err(|e| at(&p)(&e))
    }

    /// 확정 봉 추가. tick = 호가 단위(다시 받은 봉이 같은지 볼 때), now_ms = 거래소 시각.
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
                // Python 과 일부러 다르다: 같은 봉에 같은 값으로 난 충돌은 한 번만 적고 센다 — 매시간 다시 확인할 때마다 같은 줄이 쌓여 874줄 가운데 다른 봉은 13개였다(12-26)
                let told = told.get_or_insert_with(|| self.readable("conflicts.jsonl", s));
                if told.iter().any(|c| c["open_time"] == r.open_time && c["incoming"] == px(r)) { continue }
                out.conflicts += 1;
                self.log("conflicts.jsonl", &json!({"series": s.key, "open_time": r.open_time, "stored": px(o), "incoming": px(r), "at": now_ms}))?;
            } else if locked(&m, &day_file(&d)) || locked(&m, &format!("month/{}.parquet", &d[..7])) { out.locked += 1 } else { fresh.insert(r.open_time); }
        }
        let (Some(a), Some(b)) = (fresh.first().map(|t| day_of(*t)), fresh.last().map(|t| day_of(*t))) else { return Ok(out) };

        // 급변은 저장된 이웃과 견준다: 새 봉들 사이의 파일과 바로 앞·바로 뒤 파일까지 읽는다
        let mut near: Vec<&String> = files(&m).map(|(k, _)| k).filter(|k| (a.as_str()..=b.as_str()).contains(&period(k))).collect();
        near.extend(files(&m).map(|(k, _)| k).filter(|k| period(k) < a.as_str()).max_by_key(|k| period(k)));
        near.extend(files(&m).map(|(k, _)| k).filter(|k| period(k) > b.as_str()).min_by_key(|k| period(k)));
        for rel in near.into_iter().filter(|k| !days.iter().any(|d| d.starts_with(period(k)))) { have.extend(read_file(&self.path(s, rel))?.into_iter().map(|r| (r.open_time, r))) }
        let mut seq: Vec<Row> = have.values().cloned().chain(new.into_iter().filter(|r| fresh.contains(&r.open_time))).collect();
        seq.sort_by_key(|r| r.open_time);
        let seen = query::adjust(&seq, &self.actions(s)?, false);      // 주식은 원가격이라 분할일 종가가 뚝 떨어진다 — 급변은 분할을 걷어 낸 값으로 본다(저장은 원가격)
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
            // manifest 에 없는 파일 = 봉을 쓰고 manifest 를 바꾸기 전에 죽은 흔적 — 이어 붙이지 않고 새로 쓴다(have 에도 없다)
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

    /// 열린 일 파일이 manifest 와 다르면(봉을 쓰고 manifest 를 바꾸기 전에 죽음) 온전한 하루치일 때만 manifest 를 파일에 맞춘다. 반환 = 맞췄나.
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

    /// 기동 때 시리즈마다 한 번(쓰다 죽은 흔적 정리). 없거나 깨진 열린 일 파일은 그 뒤의 열린 날과 함께 목록에서 뺀다 — 저장된 마지막 봉이 앞으로 돌아가 수집이 그 봉부터 다시 받는다. 있는데 지금 못 읽는 파일(권한·열린 파일 수)은 깨진 것이 아니라 오류. 잠긴 파일은 건드리지 않는다. 반환 = 고친 파일 수.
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
                    let _ = std::fs::rename(&p, format!("{}.bad", p.display()));      // 조사용 사본 — 목록에서는 이미 뺐다(없던 파일일 수 있다)
                    m["files"].as_object_mut().map(|f| f.remove(&rel));
                    n += 1;
                }
            }
        }
        if n > 0 { self.commit(s, m)? }
        Ok(n)
    }

    /// 여러 날을 manifest 한 번으로 잠근다. 반환 = 새로 잠근 수.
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

    /// 지난달의 일 파일(모두 잠김)을 월 파일 하나로. 옛 일 파일은 7일 뒤 gc 가 지운다. 반환 = 봉 수.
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

    /// 7일이 지난 옛 일 파일을 지운다. 반환 = 지운 수.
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

    /// 수집이 지나간 날을 잠그고 지나간 달을 합친다. 기준은 달력 날짜가 아니라 마지막으로 저장한 봉의 마감 — 자정에 걸친 지연·재시작 때 그날 남은 봉이 못 들어오는 일이 없게. 반환 = 합친 달 수.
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

    /// 배당·분할 기록은 더하기만(같은 날 같은 값 = 무시). 봉보다 먼저 적는다 — 분할일 봉을 급변으로 막지 않게. 반환 = 새로 적은 수.
    pub fn add_actions(&mut self, s: &Series, acts: &[query::Action]) -> Res<usize> {
        let have = self.actions(s)?;
        let new: Vec<_> = acts.iter().filter(|a| !have.contains(a)).collect();
        for a in &new { self.log(&actions_file(s), &json!({"open_time": a.open_time, "dividend": a.dividend, "split": a.split, "recorded_at": wall_ms()}))? }
        Ok(new.len())
    }

    /// 정정 기록(저장된 파일은 그대로, 읽을 때 반영). row = 고칠 열만, None = 그 봉을 없는 것으로.
    pub fn correct(&mut self, s: &Series, open_time: i64, row: Option<Map<String, Value>>, reason: &str, evidence: &str) -> Res<()> {
        if reason.is_empty() { return Err("the correction gives no reason".into()) }
        self.log("corrections.jsonl", &json!({"series": s.key, "open_time": open_time, "op": if row.is_some() { "UPSERT" } else { "TOMBSTONE" }, "row": row, "recorded_at": wall_ms(), "reason": reason, "evidence_sha256": sha256(evidence.as_bytes())}))
    }

    /// 격리된 급변 봉 하나를 사람이 진짜라고 확인함 — 다음 append 가 경고 표시를 달고 저장한다.
    pub fn approve(&mut self, s: &Series, open_time: i64, reason: &str) -> Res<()> {
        if s.closed_at(open_time).is_none() { return Err(format!("{}: {open_time} is not the start of a bar", s.key)) }
        if self.approved(s).contains(&open_time) { return Ok(()) }
        self.log("approved_outliers.jsonl", &json!({"series": s.key, "open_time": open_time, "reason": reason, "recorded_at": wall_ms()}))
    }
}

pub fn wall_ms() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64) }
