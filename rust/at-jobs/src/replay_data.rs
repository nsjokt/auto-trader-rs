//! 재생 자료 받기 — `at-bot replay` 가 읽는 파일(봉·펀딩·1분봉·환율·상장 목록)을 지금까지 채운다. 대조 감시와 결산이 부른다. scripts/replay_data.py · sync_minutes.py · fetch_*.py 에서 옮김.
//! 재생 전에 멈추는 검사는 명세를 만들 때 한다(at-engines/src/inputs.rs). 여기는 빠진 구간만 받고, 못 받은 까닭을 돌려준다.
//! 1분봉은 묶음 파일(data.binance.vision) 대신 같은 값을 주는 봉 API 로만 받는다 — 하루 늦은 묶음과 그 뒤를 잇는 두 길이 하나가 된다.
use crate::web::{json, num, Get};
use crate::Res;
use arrow_array::{new_null_array, ArrayRef, Float32Array, Float64Array, Int32Array, Int64Array, RecordBatch, StringArray, TimestampMicrosecondArray, TimestampMillisecondArray, TimestampNanosecondArray, UInt32Array};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use at_engines::registry::{self, Feed};
use at_runtime::data::read_cols;
use at_runtime::replay::{iso_naive, parse_iso};
use parquet::arrow::{arrow_reader::ParquetRecordBatchReaderBuilder, ArrowWriter};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;
const DAY: i64 = 24 * HOUR;
/// 이보다 긴 빈칸만 '없음'으로 본다(inputs.rs 의 '빠진 분 5개'와 같게).
const HOLE: i64 = 5 * MIN;
/// 이보다 오래된 안쪽 빈칸은 거래소가 쉰 분이다 — 매번 다시 묻지 않는다.
const HOLE_BACK: i64 = 45 * DAY;
const SPOT: &str = "https://api.binance.com/api/v3";
const PERP: &str = "https://fapi.binance.com/fapi/v1";

#[cfg(private)]
#[path = "private/listing_data.rs"]
mod listing_data;

/// 새 줄: 시각(ms)과 열들. sym = 글자 열 symbol 에 적을 값.
#[derive(Default)]
pub struct Rows { pub t: Vec<i64>, pub cols: Vec<(&'static str, Vec<f64>)>, pub sym: String }
impl Rows {
    fn new(names: &[&'static str]) -> Rows { Rows { cols: names.iter().map(|n| (*n, vec![])).collect(), ..Default::default() } }
    fn push(&mut self, t: i64, v: &[f64]) { self.t.push(t); for (c, x) in self.cols.iter_mut().zip(v) { c.1.push(*x) } }
    /// 시각이 맞는 줄만 남긴다.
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

/// 새 줄을 파일에 합친다: 같은 시각은 새 줄이 이긴다(진행 중이던 봉이 닫힌 값으로), 시각순, 파일에 있던 열은 모두 남는다(새 줄에 없는 열은 빈 값). 새 줄이 없으면 그대로 둔다. utc = 새 파일의 시각 열에 시간대를 적나(1분봉 파일).
/// 옛 파일을 못 읽으면 오류 — 짧은 새 자료로 긴 이력을 덮지 않는다.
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
    order.sort_by_key(|i| (t[*i as usize], std::cmp::Reverse(*i)));      // 같은 시각은 뒤에 온 줄이 앞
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
    if r.is_err() { std::fs::remove_file(&tmp).ok(); }      // 치우기까지 안 되어도 알릴 것은 쓰기 오류다
    r.map(|_| new.t.len())
}

/// 받은 봉이 말이 되나: 시각이 봉 경계에 있고, 값이 모두 유한한 양수이고, 고가·저가가 시가·종가를 감싼다. 하나라도 아니면 그 묶음을 저장하지 않는다.
fn sane(what: &str, r: Rows, step: i64) -> Res<Rows> {
    let v = |i: usize, k: usize| r.cols[k].1[i];
    let ok = |i: usize| r.t[i] % step == 0 && (0..4).all(|k| v(i, k).is_finite() && v(i, k) > 0.0) && v(i, 1) >= v(i, 0).max(v(i, 3)) && v(i, 2) <= v(i, 0).min(v(i, 3)) && v(i, 4) >= 0.0;
    match (0..r.t.len()).find(|i| !ok(*i)) { Some(i) => Err(format!("{what}: odd bar {} {:?}", stamp(r.t[i]), (0..5).map(|k| v(i, k)).collect::<Vec<_>>())), None => Ok(r) }
}
fn stamp(ms: i64) -> String { iso_naive(ms * 1000)[..16].replace('T', " ") }
/// 받은 뒤의 검사 — 파일의 마지막 시각이 want 까지 왔나. 답이 200 이어도 비었거나 짧으면 여기서 걸린다.
fn reached(p: &Path, tcol: &str, want: i64) -> Res<()> {
    match times(p, tcol)?.last() {
        None => Err("not one row".into()),
        Some(t) if *t < want => Err(format!("stopped at {} (should reach {})", stamp(*t), stamp(want))),
        _ => Ok(()),
    }
}

/// 파일의 시각들(ms, 시각순). 없으면 빈 목록.
fn times(p: &Path, tcol: &str) -> Res<Vec<i64>> {
    if !p.exists() { return Ok(vec![]) }
    let mut t: Vec<i64> = read_cols(p, &[tcol])?.remove(0).i()?.into_iter().map(|t| t.div_euclid(1_000_000)).collect();
    t.sort_unstable();
    Ok(t)
}

pub struct Src<'a> { pub data: &'a Path, pub now: i64, pub get: Get<'a>, pub pause: Duration }

impl Src<'_> {
    /// 거래소 한도를 운영 프로그램들과 같은 IP 로 나눠 쓴다 — 요청마다 쉰다.
    fn ask(&self, url: &str) -> Res<Value> { std::thread::sleep(self.pause); json(self.get, url) }

    /// 바이낸스 봉 [a, b)(ms). 상장 전부터 물으면 상장한 봉부터 온다.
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
    /// 업비트 unit 분봉(1440 = 일봉)을 to(ms, 빼고)에서 뒤로 a(ms)까지.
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
    /// OKX 무기한 봉을 뒤에서부터 a(ms)까지. 거래량 = 계약 수(파일이 그렇다).
    fn okx(&self, coin: &str, bar: &str, step: i64, a: i64) -> Res<Rows> {
        let mut r = Rows::new(&["open", "high", "low", "close", "volume", "close_time"]);
        let mut to = i64::MAX;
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

    /// Bybit 무기한 봉을 뒤에서부터 a(ms)까지.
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
        r.only(|t| t > last);      // 한 번에 200개라 앞이 넘친다
        merge(p, "timestamp", &r, false)?;
        self.paid(p)
    }

    /// 후보 시험(at-lab)이 읽는 파일 하나를 지금까지 — 이름이 거래소·종목·주기를 말한다(at-lab/src/data.rs file). 있는 파일만 잇는다. 닫힌 봉만 저장한다.
    /// 반환 = 이미 저장돼 있던 봉 가운데 거래소 값과 달라 바꾼 것(시각 ms, 마지막 봉은 덜 찬 채 저장되던 자리라 뺀다). 수집 때의 덜 찬 봉이 굳어 있던 일이 있었다(11-22 OKX 461개).
    pub fn file(&self, f: &str) -> Res<Vec<i64>> {
        let (p, stem) = (self.data.join(f), f.strip_suffix(".parquet").ok_or_else(|| format!("{f}: not a bar file"))?);
        if !p.exists() { return Err(format!("{f}: a file that does not exist is not extended")) }
        let x: Vec<&str> = stem.split(['/', '_']).collect();
        let base = |s: &'_ str| s.strip_suffix("USDT").filter(|b| !b.is_empty()).map(String::from).ok_or_else(|| format!("{f}: unknown symbol"));
        match x[..] {
            ["futures", "OKX", s, "funding"] => return self.okx_funding(&base(s)?).map(|_| vec![]),
            ["futures", "BYBIT", s, "funding"] => return self.bybit_funding(&p, &base(s)?).map(|_| vec![]),
            ["futures", s, "funding", "full"] => return self.funding(&p, &base(s)?, 0).and_then(|_| self.paid(&p)).map(|_| vec![]),
            _ => {}
        }
        let of = |tf: &str| Ok(match tf.to_lowercase().as_str() { "1h" => HOUR, "2h" => 2 * HOUR, "4h" => 4 * HOUR, "8h" => 8 * HOUR, "1d" => DAY, _ => return Err(format!("{f}: unknown interval")) });
        let shut = |step: i64| self.now.div_euclid(step) * step;
        let (step, get): (i64, Box<dyn Fn(i64) -> Res<Rows>>) = match x[..] {
            ["futures", s, tf, "fut"] => { let (s, k) = (s.to_string(), of(tf)?); (k, Box::new(move |a| self.binance(PERP, &s, tf, k, a, shut(k)))) }
            ["ohlcv", "OKX", c, "USDT", "SWAP", tf] if of(tf)? <= 4 * HOUR => { let k = of(tf)?; (k, Box::new(move |a| self.okx(c, tf, k, a))) }
            ["ohlcv", "BYBIT", s, tf] if of(tf)? != 8 * HOUR => { let (c, k) = (base(s)?, of(tf)?); let iv = if k == DAY { "D".to_string() } else { (k / MIN).to_string() }; (k, Box::new(move |a| self.bybit(&c, &iv, k, a, shut(k)))) }
            ["ohlcv", c, "KRW", tf, "upbit"] if ![2 * HOUR, 8 * HOUR].contains(&of(tf)?) => { let k = of(tf)?; (k, Box::new(move |a| self.upbit(c, k / MIN, a, shut(k)))) }
            ["ohlcv", s, tf] => { base(s)?; let k = of(tf)?; (k, Box::new(move |a| self.binance(SPOT, s, tf, k, a, shut(k)))) }
            _ => return Err(format!("{f}: unknown source — make it from shorter bars or add a way to fetch it")),
        };
        let old = ohlc(&p)?;
        let last = old.last().map(|x| x.0);
        self.bars(&p, step, 0, &|a| { let mut r = get(a)?;
            // when an exchange that is read backwards gives an empty answer (200) for a page in the middle, it reads like the 'end of the data' — without reaching the saved end a hole would stay, so nothing is written
            if r.t.iter().min() > last.as_ref() || r.t.is_empty() { return Err(format!("{f}: does not reach back to the saved end ({}) — fetched again next time", last.map_or("none".into(), stamp))) }
            r.only(|t| (a..shut(step)).contains(&t)); Ok(r) })?;
        let new: BTreeMap<i64, [f64; 4]> = ohlc(&p)?.into_iter().collect();
        if new.len() < old.len() { return Err(format!("{f}: fewer bars after the fetch {} → {}", old.len(), new.len())) }
        Ok(old.into_iter().filter(|(t, x)| Some(*t) != last && new.get(t).is_none_or(|y| x.iter().zip(y).any(|(a, b)| !((a - b).abs() <= 1e-9 * b.abs())))).map(|x| x.0).collect())
    }

    /// 봉 파일 하나를 지금까지: 방금 닫힌 봉이 그 봉이 닫힌 뒤에 저장돼 있으면 그대로, 아니면 마지막 봉의 이틀 앞부터(없는 파일은 days 일).
    fn bars(&self, p: &Path, step: i64, days: i64, fetch: &dyn Fn(i64) -> Res<Rows>) -> Res<()> {
        let (last, closed) = (times(p, "open_time")?.last().copied(), self.now.div_euclid(step) * step);
        let saved = p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);      // 저장한 때를 모르면 0 = 다시 받는다
        if last.is_some_and(|l| l >= closed || l == closed - step && saved >= closed) { return Ok(()) }
        merge(p, "open_time", &fetch(last.map_or(self.now - days * DAY, |l| l - 2 * DAY))?, false)?;
        reached(p, "open_time", closed - step)
    }
    fn spot(&self, coin: &str, iv: &str, step: i64, days: i64) -> Res<()> {
        self.bars(&self.data.join(format!("ohlcv/{coin}USDT_{iv}.parquet")), step, days, &|a| self.binance(SPOT, &format!("{coin}USDT"), iv, step, a, self.now))
    }

    /// 재생은 안 읽지만 화면이 읽는 바이낸스 현물 봉(거래 화면의 장세 = 1d · 메신저 !ask = 2h). 있는 파일만 잇는다.
    fn shown(&self, bad: &mut Vec<String>, coin: &str, iv: &str, step: i64) {
        if !self.data.join(format!("ohlcv/{coin}USDT_{iv}.parquet")).exists() { return }
        match self.spot(coin, iv, step, 0) { Err(e) if self.gone(coin, &e) => eprintln!("{coin} {iv}: a coin delisted from spot — there are no more bars to fetch ({e})"), r => note(bad, &format!("{coin} {iv}"), r) }
    }
    /// 현물에서 내려간 코인인가 — 바이낸스는 없는 종목이면 -1121, 거래를 끝낸 종목이면 200 과 빈 목록(XMR, 2024-02)을 준다. 못 물었으면 아니라고 본다(= 실패로 남는다).
    fn gone(&self, coin: &str, why: &str) -> bool {
        why.contains("-1121") || self.ask(&format!("{SPOT}/exchangeInfo?symbol={coin}USDT")).is_ok_and(|v| v["symbols"][0]["status"] == "BREAK")
    }

    /// 바이낸스 실정산 펀딩을 마지막 기록 뒤부터(없는 파일은 days 일).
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
    /// 정산은 길어야 8시간마다 — 마지막 정산이 그보다 오래됐으면 덜 받은 것이다.
    fn paid(&self, p: &Path) -> Res<()> { reached(p, "timestamp", self.now - 8 * HOUR - 10 * MIN) }
    /// OKX 실정산 펀딩(최근 약 3개월만 준다 — 쌓아야 이력이 남는다).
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

    /// 바이낸스 1분봉 [a, b)(ms) 가운데 빠진 구간만 — 닫힌 분까지. 받은 뒤 다시 세어 앞(whole 일 때 — 아니면 그 뒤에 상장했을 수 있다)이나 뒤가 비었으면 오류. 안쪽 빈칸은 거래소가 쉰 분이라 알리기만 한다. 재생처럼 파일을 겹쳐 읽는다: 무기한은 연구 표본(m73)이 덮은 분을 다시 받지 않는다.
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
            // 이어진 분의 간격은 1분이다. 끝은 b 자신(그 분은 빼고)이라 한 분 모자란 것까지 정상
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

    /// 바이낸스 USDT 무기한 상장 목록(상장일·상태) → futures/perp_listing.json. 재생이 무기한 없는 코인을 숏하지 않게.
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
    /// 20시간 안에 받은 파일인가.
    fn young(&self, p: &Path) -> bool { p.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d < Duration::from_secs(20 * 3600))) }

    /// 네이버(하나은행 고시) 달러/원 일별 종가 — 운영 김프 환율과 같은 소스. 파일의 마지막 날 일주일 앞까지.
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
        reached(&p, "timestamp", self.now - 10 * DAY)      // 고시가 없는 가장 긴 연휴보다 길게
    }

    /// 그 전략을 [start, 지금](ms) 재생하는 데 필요한 자료를 모두 지금까지. 반환 = 못 받은 것(비면 다 받음). 하나가 안 되어도 나머지는 받는다.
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
            // shortcut: OKX 2시간봉만(지금 켜진 엔진 넷) — 다른 거래소·주기를 켜면 여기에 더한다
            Some(Feed::Okx) => for c in coins {
                note(&mut bad, &format!("{c} OKX 2h"), self.bars(&path(format!("ohlcv/OKX_{c}_USDT_SWAP_2H.parquet")), 2 * HOUR, 1500, &|a| self.okx(&c, "2H", 2 * HOUR, a)));
                note(&mut bad, &format!("{c} OKX funding"), self.okx_funding(&c));
                self.shown(&mut bad, &c, "2h", 2 * HOUR);
                let small = path(format!("ohlcv/OKX_{c}_USDT_SWAP_5m.parquet"));      // 화면의 봉 돋보기
                if small.exists() { note(&mut bad, &format!("{c} OKX 5m"), self.bars(&small, 5 * MIN, 0, &|a| self.okx(&c, "5m", 5 * MIN, a))) }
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

    /// 김프 원화 이체 구간들("XRP:시작초:끝초,…")의 두 다리 1분봉 — 재생이 1시간봉 안 가격 대신 끼운다. 한쪽 답이 비면(그 코인이 그때 없었다) 알리고 넘어간다: 그 구간은 1시간봉으로 돈다.
    pub fn kimp_windows(&self, list: &str) -> Res<()> {
        for w in list.split(',') {
            let x: Vec<&str> = w.split(':').collect();
            let at = |i: usize| x.get(i).and_then(|v| v.parse::<i64>().ok()).map(|v| v * 1000);
            let (Some(a), Some(b), true) = (at(1), at(2), x.len() == 3 && !x[0].is_empty() && x[0].bytes().all(|c| c.is_ascii_alphanumeric())) else { return Err(format!("a span is written coin:startsecond:endsecond — {w}")) };
            if a >= b { return Err(format!("the start is later than the end — {w}")) }
            let (c, b) = (x[0], b.min(self.now.div_euclid(MIN) * MIN));      // 닫힌 분까지
            for (name, mut r) in [(format!("{c}_KRW_1m_upbit"), self.upbit(c, 1, a, b)?), (format!("{c}USDT_1m"), self.binance(SPOT, &format!("{c}USDT"), "1m", MIN, a, b)?)] {
                r.only(|t| (a..b).contains(&t));      // 업비트는 200개씩이라 앞이 넘친다
                r.cols.truncate(4);
                if merge(&self.data.join(format!("ohlcv_kimp_1m/{name}.parquet")), "open_time", &r, false)? == 0 { eprintln!("{name} {w}: no 1-minute bars") } else if (r.t.len() as i64) < (b - a) / MIN { eprintln!("{name} {w}: only {} 1-minute bars — empty minutes run on the 1-hour bar", r.t.len()) }
            }
        }
        Ok(())
    }
}

/// Bybit 도 거절이 HTTP 200 이다 — retCode 가 0 이 아니면 오류.
fn bybit_list<'a>(coin: &str, v: &'a Value) -> Res<&'a Vec<Value>> { v["result"]["list"].as_array().filter(|_| v["retCode"] == 0).ok_or_else(|| format!("Bybit {coin}: {v}")) }
/// 파일의 (시각 ms, 시가·고가·저가·종가), 시각순.
fn ohlc(p: &Path) -> Res<Vec<(i64, [f64; 4])>> {
    let mut c = read_cols(p, &["open_time", "open", "high", "low", "close"])?;
    let t = c.remove(0).i()?;
    let v: Vec<Vec<f64>> = c.into_iter().map(|x| x.f()).collect::<Res<_>>()?;
    let mut l: Vec<_> = t.iter().enumerate().map(|(i, t)| (t.div_euclid(1_000_000), [v[0][i], v[1][i], v[2][i], v[3][i]])).collect();
    l.sort_by_key(|x| x.0);
    Ok(l)
}
/// OKX 는 거절도 HTTP 200 과 빈 목록으로 준다 — 코드가 0 이 아니면 '자료 끝'이 아니라 오류다.
fn okx_data<'a>(coin: &str, v: &'a Value) -> Res<&'a Vec<Value>> { v["data"].as_array().filter(|_| v["code"] == "0").ok_or_else(|| format!("OKX {coin}: {v}")) }
fn note(bad: &mut Vec<String>, what: &str, r: Res<()>) { if let Err(e) = r { bad.push(format!("{what}: {e}")) } }
fn strs(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect() }

/// 명령 `at-jobs replaydata <전략> <시작 날짜>` 또는 `replaydata kimp-windows <구간들>` — 자료 폴더 = AT_DATA_ROOT 또는 data/.
pub fn main(strategy: &str, start: &str, now: f64) -> Res<()> {
    let data = PathBuf::from(std::env::var("AT_DATA_ROOT").unwrap_or_else(|_| "data".into()));
    let src = Src { data: &data, now: (now * 1000.0) as i64, get: &crate::web::get, pause: Duration::from_millis(250) };
    if strategy == "kimp-windows" { return src.kimp_windows(start) }
    let bad = src.ready(&at_runtime::yaml::config(Path::new("config.yaml"))?, strategy, parse_iso(&format!("{start}T00:00:00"))? / 1000);
    if bad.is_empty() { println!("{strategy}: replay data fetched up to now"); Ok(()) } else { Err(format!("{strategy}: not fetched — {}", bad.join(" · "))) }
}
