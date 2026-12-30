//! Bar file reading — the same rows as the old Python readers (backtest/replay/data.candles, the hourly loader, replay_run._read_minutes).
use arrow_array::{Array, ArrayRef, Float32Array, Float64Array, Int64Array, RecordBatch, StringArray, TimestampMicrosecondArray, TimestampMillisecondArray, TimestampNanosecondArray, TimestampSecondArray, UInt64Array};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::arrow::ProjectionMask;

use std::path::{Path, PathBuf};

/// 봉 하나. t = 봉 시작 epoch 초(Python datetime → timestamp: 마이크로초 단위).
#[derive(Clone, Debug, PartialEq)]
pub struct Candle { pub t: f64, pub open: f64, pub high: f64, pub low: f64, pub close: f64, pub volume: f64 }

/// 1분봉 열(시간순). t = epoch 초(정수, 내림).
#[derive(Debug, Default)]
pub struct Minutes { pub t: Vec<f64>, pub o: Vec<f64>, pub h: Vec<f64>, pub l: Vec<f64>, pub c: Vec<f64> }

pub type Res<T> = Result<T, String>;

/// 이름으로 열을 읽어 i64(시각 = ns·정수)·f64·글자로(빈 칸: 글자 = 빈 글자, 수·시각 = NaN 이라 시각으로는 못 읽는다). 시각 열은 Timestamp(ns, tz 유무 무관 — UTC ns) 또는 Int64.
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

/// 파일에 있는 열 이름.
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
            (_, o) => { let mut a = std::mem::replace(self, Col::F(vec![])).f()?; a.extend(o.f()?); *self = Col::F(a) }      // 한쪽 묶음에만 빈 칸이 있음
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
    let ints = |v: &dyn Fn(usize) -> i64| Some(if a.null_count() == 0 { Col::I((0..a.len()).map(v).collect()) } else { Col::F((0..a.len()).map(|i| if nan(i) { f64::NAN } else { v(i) as f64 }).collect()) });      // 빈 칸을 0(1970년·거래량 없음)으로 읽지 않는다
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

/// ns → Python datetime(마이크로초로 자름) → timestamp 초.
fn ns_to_secs(ns: i64) -> f64 { (ns.div_euclid(1000)) as f64 / 1e6 }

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

/// backtest/replay/data.candles(resample 없음): 시각순 정렬 → 같은 시각 첫 행 → 종가 NaN·0 이하 버림.
pub fn read_candles(path: &Path) -> Res<Vec<Candle>> {
    let mut rows = ohlcv(path)?;
    rows.sort_by_key(|r| r.0);                       // 안정 정렬(같은 시각은 파일 순서 — pandas 기본 정렬은 불안정: 중복이 있으면 골든이 잡는다)
    rows.dedup_by_key(|r| r.0);
    Ok(rows.into_iter().filter(|r| r.1[3] > 0.0).map(to_candle).collect())   // NaN > 0 = 거짓
}

/// The old hourly loader: files joined in order, the earlier file wins at the same time, then sorted by time. No value filtering.
pub fn load_1h(files: &[PathBuf]) -> Res<Vec<Candle>> {
    let mut rows = vec![];
    for f in files.iter().filter(|f| f.exists()) {                      // 앞뒤 자료 가운데 하나만 있어도 된다 — 하나도 없으면 아래에서 오류
        let r = ohlcv(f)?;
        if r.iter().any(|x| x.1[3].is_nan()) { return Err(format!("{}: a bar without a close", f.display())) }
        rows.extend(r);
    }
    if rows.is_empty() { return Err(format!("no 1-hour bar file: {files:?}")); }
    rows.sort_by_key(|r| r.0);                       // 안정 정렬 + 이웃 중복 제거 = 앞 파일 첫 행(해시 집합은 재생 시간의 70% 였다, 12-22 프로파일)
    rows.dedup_by_key(|r| r.0);
    Ok(rows.into_iter().map(to_candle).collect())
}

/// core/sim_runner.funding_rows: 그 거래소 실제 이력(real, 없을 수 있음) + 그 이력이 시작하기 전 구간만 Binance 전체 이력(base, 필수). (ms, 요율) 시각순.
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
/// 주식 일봉: 날짜순 (날짜, (시가, 종가)), 같은 날 첫 행(시가 열이 없으면 종가 — 시험 고정본) + 그 가격의 단위 = 지금까지 액면분할 배율의 곱(core/equity_data.fetch_equity 가 같은 파일에 적는다. 칸이 없는 옛 파일 = None).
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
/// 주당 배당: (배당락일, 금액).
pub fn read_dividends(path: &Path) -> Res<Vec<(String, f64)>> {
    let mut c = read_cols(path, &["ex_date", "amount"])?.into_iter();
    let (t, a) = (c.next().unwrap().i()?, c.next().unwrap().f()?);
    if let Some(x) = a.iter().find(|x| x.is_nan() || **x < 0.0) { return Err(format!("{}: odd dividend amount {x}", path.display())) }
    Ok(t.into_iter().map(day_iso).zip(a).collect())
}

/// 일별 종가 표(환율): (1970-01-01 부터의 날, 종가) 날짜순, 종가 없음 버림.
pub fn read_daily(path: &Path) -> Res<Vec<(i64, f64)>> {
    let mut c = read_cols(path, &["timestamp", "close"])?.into_iter();
    let (t, v) = (c.next().unwrap().i()?, c.next().unwrap().f()?);
    let mut out: Vec<(i64, f64)> = t.into_iter().map(|t| t.div_euclid(86_400_000_000_000)).zip(v).filter(|x| !x.1.is_nan()).collect();
    out.sort_by_key(|x| x.0);
    Ok(out)
}

/// replay_run._perp_days(M96): 1분봉 파일을 이어(같은 분은 앞 파일) UTC 하루씩 묶은 일봉 — 시가 = 그날 첫 분, 고가·저가 = 그날 전체, 종가 = 마지막 분.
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
            _ => {}                                   // 자정에 시작하지 않는 날(상장 당일·빠진 분) — 낮 가격을 자정 가격으로 쓰지 않는다
        }
    }
    out
}

/// replay_run._read_minutes: 있는 파일을 이어 같은 시각 첫 행 → 시각순, t = ns // 1e9.
pub fn read_minutes(files: &[PathBuf]) -> Res<Minutes> {
    let mut rows: Vec<(i64, [f64; 4])> = vec![];
    for f in files.iter().filter(|f| f.exists()) {                      // load_1h 와 같음
        let mut c = read_cols(f, &["open_time", "open", "high", "low", "close"])?.into_iter();
        let t = c.next().unwrap().i()?;
        let v: Vec<Vec<f64>> = c.map(|x| x.f()).collect::<Res<_>>()?;
        if v.iter().flatten().any(|x| x.is_nan()) { return Err(format!("{}: a minute bar with an empty value", f.display())) }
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
