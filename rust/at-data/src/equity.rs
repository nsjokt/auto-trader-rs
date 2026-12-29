//! 미국 주식·ETF 일봉·배당·분할 — 야후 답 하나에서 두 가지를 만든다: ① 주식 엔진이 읽는 파일 {종목}_1d·_div.parquet(배당·분할 조정가 + 단위) ② 시세 저장소의 원가격 봉과 배당·분할 기록.
//! 하나로 합치기 전 = core/equity_data.py + exec/equity_venue.refresh(①)와 core/marketdata/equity.py(②), 둘 다 yfinance.
use crate::{calendar as cal, query::Action, store::{parquet, put, Added, Row, Series, Writer}};
use arrow_array::{ArrayRef, Float64Array, Int64Array, TimestampNanosecondArray};
use at_runtime::data::{read_open_close, Res};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

const DAY_NS: i64 = cal::DAY_MS * 1_000_000;

/// 하루치. 야후 값 그대로 = 지금 주식 수 기준(분할 반영, 배당 미반영), adj = 배당까지 조정한 종가. 없는 값 = NaN·None(0 이 아니다).
#[derive(Clone, Debug)]
pub struct Day { pub day: i64, pub open: f64, pub high: f64, pub low: f64, pub close: f64, pub adj: f64, pub volume: Option<i64> }
/// 날짜순. 배당·분할은 하루에 하나로 모은 것(배당 = 합, 분할 = 곱).
#[derive(Clone, Debug, Default)]
pub struct Daily { pub days: Vec<Day>, pub dividends: Vec<(i64, f64)>, pub splits: Vec<(i64, f64)> }

/// 늘 전 기간을 받는다: 조정가는 배당이 나올 때마다 과거 전체가 바뀐다 — 최근만 받아 이으면 이음새에 배당만큼 가짜 하락이 남는다.
pub fn url(sym: &str, now_ms: i64) -> Res<String> {
    if sym.is_empty() || !sym.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') { return Err(format!("종목 이름 이상: {sym:?}")) }
    Ok(format!("https://query1.finance.yahoo.com/v8/finance/chart/{sym}?period1=0&period2={}&interval=1d&includePrePost=false&events=div%2Csplits", now_ms / 1000))
}

pub fn parse(sym: &str, v: &Value) -> Res<Daily> {
    let bad = |w: &str| format!("{sym} 야후 답: {w}");
    if !v["chart"]["error"].is_null() { return Err(bad(&v["chart"]["error"].to_string())) }
    let r = &v["chart"]["result"][0];
    let m = &r["meta"];
    if m["symbol"] != sym || m["dataGranularity"] != "1d" || m["exchangeTimezoneName"] != "America/New_York" { return Err(bad(&format!("다른 종목이거나 미국 일봉이 아님 {} {} {}", m["symbol"], m["dataGranularity"], m["exchangeTimezoneName"]))) }
    let list = |x: &Value, k: &str| x.as_array().cloned().ok_or_else(|| bad(&format!("{k} 없음")));
    let t = list(&r["timestamp"], "timestamp")?;
    let q = &r["indicators"]["quote"][0];
    let cols = [&q["open"], &q["high"], &q["low"], &q["close"], &r["indicators"]["adjclose"][0]["adjclose"], &q["volume"]].map(|x| list(x, "가격 열"));      // 조정 종가가 없는 답을 원가격으로 읽지 않는다
    let [o, h, l, c, a, vol] = cols;
    let (o, h, l, c, a, vol) = (o?, h?, l?, c?, a?, vol?);
    if [&o, &h, &l, &c, &a, &vol].iter().any(|x| x.len() != t.len()) { return Err(bad("열 길이가 서로 다름")) }
    let f = |x: &Value| x.as_f64().unwrap_or(f64::NAN);      // 야후는 없는 값을 null 로 준다
    let ny = |x: &Value| x.as_i64().map(|s| cal::ny_day(s * 1000)).ok_or_else(|| bad("시각이 숫자가 아님"));
    let mut out = Daily::default();
    for i in 0..t.len() {
        let d = Day { day: ny(&t[i])?, open: f(&o[i]), high: f(&h[i]), low: f(&l[i]), close: f(&c[i]), adj: f(&a[i]), volume: vol[i].as_i64() };
        match out.days.last() {
            Some(p) if p.day > d.day => return Err(bad("날짜 순서가 섞임")),
            Some(p) if p.day == d.day => { out.days.pop(); }       // 장중에는 오늘이 두 줄로 온다 — 뒤의 것이 지금 값
            _ => {}
        }
        out.days.push(d);
    }
    let events = |k: &str, val: &dyn Fn(&Value) -> Option<f64>| -> Res<Vec<(i64, f64)>> {
        let mut e = r["events"][k].as_object().into_iter().flatten().map(|(_, x)| Ok((ny(&x["date"])?, val(x).filter(|v| *v > 0.0 && v.is_finite()).ok_or_else(|| bad(&format!("{k} 이상 {x}")))?))).collect::<Res<Vec<_>>>()?;
        e.sort_by_key(|x| x.0);
        Ok(e)
    };
    let merge = |e: Vec<(i64, f64)>, add: fn(f64, f64) -> f64| e.into_iter().fold(vec![], |mut o: Vec<(i64, f64)>, x| { match o.last_mut() { Some(p) if p.0 == x.0 => p.1 = add(p.1, x.1), _ => o.push(x) } o });
    out.dividends = merge(events("dividends", &|x| x["amount"].as_f64())?, |a, b| a + b);
    out.splits = merge(events("splits", &|x| Some(x["numerator"].as_f64()? / x["denominator"].as_f64()?))?, |a, b| a * b);
    Ok(out)
}

impl Daily {
    /// 이 답의 가격 단위 = 지금까지 분할 배율의 곱. 가격과 같은 파일에 적어야 지갑이 둘을 어긋나게 읽지 않는다(맞추는 곳 = rust/at-engines/src/equity.rs rebase).
    pub fn unit(&self) -> f64 { self.splits.iter().map(|x| x.1).product() }

    /// 엔진 파일의 봉: 확정된 날까지, 종가 있는 날만. 시가·고가·저가도 종가와 같은 비율로 조정. 시가 0 = 없는 값(그대로 두면 시가 청산이 0 원 체결이 된다).
    fn adjusted(&self, now_ms: i64) -> Vec<Day> {
        let last = cal::last_done(now_ms);
        self.days.iter().filter(|d| d.day <= last && d.adj > 0.0 && d.close > 0.0).map(|d| {
            let k = d.adj / d.close;
            Day { open: Some(d.open * k).filter(|x| *x > 0.0).unwrap_or(f64::NAN), high: d.high * k, low: d.low * k, close: d.adj, ..d.clone() }
        }).collect()
    }

    /// 저장소의 봉: 분할을 되돌린 진짜 원가격(그 날 뒤에 있었던 분할의 곱), 거래소가 연 날만, 확정된 것만, since(ms) 부터.
    pub fn raw(&self, since: i64, now_ms: i64) -> Res<(Vec<Row>, Vec<Action>)> {
        let bar = |d: i64| self.days.binary_search_by_key(&d, |x| x.day).is_ok() || self.days.last().is_none_or(|x| x.day < d);
        if let Some(x) = self.dividends.iter().chain(&self.splits).find(|x| !bar(x.0)) { return Err(format!("배당·분할이 봉 없는 날에 있음: {} {}", cal::iso(x.0), x.1)) }
        let at = |v: &[(i64, f64)], d: i64| v.iter().find(|x| x.0 == d).map_or(0.0, |x| x.1);
        let (mut rows, mut acts, last) = (vec![], vec![], cal::last_done(now_ms));
        for d in self.days.iter().filter(|d| d.day <= last) {
            let Some((t, _)) = cal::session(d.day).filter(|x| x.0 >= since) else { continue };
            if [d.open, d.high, d.low, d.close].iter().all(|x| x.is_nan()) { continue }      // 빈 줄 = 받지 못한 봉. 일부만 빈 줄은 관문이 막는다
            let k: f64 = self.splits.iter().filter(|x| x.0 > d.day).map(|x| x.1).product();
            rows.push(Row { open_time: t, open: d.open * k, high: d.high * k, low: d.low * k, close: d.close * k, base_vol: d.volume.map_or(f64::NAN, |v| v as f64 / k), quote_vol: None, source: "yahoo_raw".into(), ingested_at: now_ms, gate_version: 0, flag: 0 });
            let a = Action { open_time: t, dividend: at(&self.dividends, d.day), split: at(&self.splits, d.day) };
            if a.dividend > 0.0 || a.split > 0.0 { acts.push(a) }
        }
        Ok((rows, acts))
    }
}

/// 엔진 파일 둘을 새 답으로 통째로 바꾼다(섞지 않는다 — 한 파일의 가격은 모두 같은 단위여야 한다). 옛 파일과 이어지지 않으면 아무것도 쓰지 않고 오류. 반환 = 일봉 수.
pub fn write_files(dir: &Path, sym: &str, y: &Daily, now_ms: i64) -> Res<usize> {
    let rows = y.adjusted(now_ms);
    if rows.is_empty() { return Err(format!("{sym}: 확정된 일봉이 없는 답")) }
    let p = dir.join(format!("{sym}_1d.parquet"));
    let old = read_open_close(&p);
    if let (Err(e), true) = (&old, p.exists()) { eprintln!("{sym}: 옛 일봉 파일을 못 읽어 견주지 않고 새로 바꿈: {e}") }
    if let Ok((old, unit)) = old {
        let new: HashMap<String, f64> = rows.iter().map(|r| (cal::iso(r.day), r.close)).collect();
        let lost: Vec<&String> = old.iter().map(|x| &x.0).filter(|d| !new.contains_key(*d)).collect();
        if let Some(d) = lost.first() { return Err(format!("{sym}: 받은 자료에 옛 날짜 {}일이 없음({d} 등) — 섞지 않고 옛 파일을 그대로 둠. 계속되면 그 파일을 지우고 새로 받는다", lost.len())) }
        // 가격이 바뀐 배율 = 단위가 바뀐 배율이어야 한다: 분할 기록이 빠진 답이나 가격만 먼저 분할된 답을 쓰면 지갑이 반 토막 난다. 배당 조정은 며칠에 이만큼 바뀌지 않는다
        if let (Some(u), Some((d, (_, c)))) = (unit, old.last()) {
            let gap = c / new[d] / (y.unit() / u);
            if !(0.87..1.15).contains(&gap) { return Err(format!("{sym}: {d} 종가가 옛 파일과 어긋남({gap:.3}배) — 분할 기록(단위 {u} → {})과 가격이 맞지 않는 답이라 옛 파일을 그대로 둠", y.unit())) }
        }
    }
    let day = |d: Vec<i64>| -> ArrayRef { Arc::new(TimestampNanosecondArray::from_iter_values(d.into_iter().map(|d| d * DAY_NS))) };
    let f = |g: fn(&Day) -> f64| -> ArrayRef { Arc::new(rows.iter().map(|r| Some(g(r)).filter(|x| x.is_finite())).collect::<Float64Array>()) };
    let b = parquet(vec![
        ("open_time", day(rows.iter().map(|r| r.day).collect())), ("open", f(|r| r.open)), ("high", f(|r| r.high)), ("low", f(|r| r.low)), ("close", f(|r| r.close)),
        ("volume", Arc::new(rows.iter().map(|r| r.volume).collect::<Int64Array>())), ("unit", Arc::new(Float64Array::from(vec![y.unit(); rows.len()]))),
    ])?;
    if !y.dividends.is_empty() {      // 배당이 먼저: 가격 파일에 그날이 보이면 배당도 이미 와 있다(day.rs 가 가격 파일을 보고 진행시킨다)
        put(&dir.join(format!("{sym}_div.parquet")), &parquet(vec![("ex_date", day(y.dividends.iter().map(|x| x.0).collect())), ("amount", Arc::new(Float64Array::from_iter_values(y.dividends.iter().map(|x| x.1))))])?)?;
    }
    put(&p, &b)?;
    Ok(rows.len())
}

/// store 가 한 번에 쓰는 봉 수. 일봉 하나가 파일 하나라 첫 등록(10년 치)을 통째로 쓰면 그 20여 초 동안 다른 시리즈의 새 봉이 저장을 기다린다(12-26 전환 때 실측).
pub const PART: usize = 60;
/// 저장소에 아직 없는 확정 봉과 그 구간의 배당·분할을 오래된 것부터 PART 개까지 넣는다(added == PART 면 더 있을 수 있다). seed(ms) = 저장소가 비었을 때 시작.
pub fn store(w: &mut Writer, s: &Series, y: &Daily, seed: i64, now_ms: i64) -> Res<Added> {
    let since = w.last(s)?.map_or(seed, |r| r.open_time + 1);
    let (mut rows, mut acts) = y.raw(since, now_ms).map_err(|e| format!("{}: {e}", s.key))?;
    rows.truncate(PART);
    acts.retain(|a| rows.last().is_some_and(|r| a.open_time <= r.open_time));
    w.add_actions(s, &acts)?;
    let out = w.append(s, rows, 0.01, now_ms)?;
    w.settle(s, now_ms)?;
    Ok(out)
}

/// 답 하나를 엔진 파일(files = 폴더)과 저장소에 함께 쓴다. 한쪽이 막혀도 다른 쪽은 쓴다 — 저장소의 관문이 막은 봉 때문에 주식 엔진이 멈추지 않게, 그 반대도.
pub fn keep(w: &mut Writer, s: &Series, files: Option<&Path>, sym: &str, y: &Daily, seed: i64, now_ms: i64) -> (Res<usize>, Res<Added>) {
    (files.map_or(Ok(0), |d| write_files(d, sym, y, now_ms)), store(w, s, y, seed, now_ms))
}
