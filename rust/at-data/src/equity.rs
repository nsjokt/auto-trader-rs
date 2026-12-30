//! 주식·ETF 일봉·배당·분할(나라마다 다른 것은 venue::Stocks, 출처마다 다른 것은 source::Source 가 답한다) — 출처의 답 하나에서 두 가지를 만든다: ① 주식 엔진이 읽는 파일 {종목}_1d·_div.parquet(배당·분할 조정가 + 단위) ② 시세 저장소의 원가격 봉과 배당·분할 기록.
//! 하나로 합치기 전 = core/equity_data.py + exec/equity_venue.refresh(①)와 core/marketdata/equity.py(②), 둘 다 yfinance.
use crate::{calendar::{self as cal, Calendar}, gate, query::Action, store::{parquet, put, Added, Row, Series, Writer}, venue::Stocks};
use arrow_array::{ArrayRef, Float64Array, Int64Array, TimestampNanosecondArray};
use at_core::fill::py_naive_str;
use at_runtime::data::{read_candles, read_open_close, Res};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

const DAY_NS: i64 = cal::DAY_MS * 1_000_000;

/// 하루치. 출처의 값 = 지금 주식 수 기준(분할 반영, 배당 미반영), adj = 배당까지 조정한 종가. 없는 값 = NaN·None(0 이 아니다).
#[derive(Clone, Debug)]
pub struct Day { pub day: i64, pub open: f64, pub high: f64, pub low: f64, pub close: f64, pub adj: f64, pub volume: Option<i64> }
/// 날짜순. 배당·분할은 하루에 하나로 모은 것(배당 = 합, 분할 = 곱).
#[derive(Clone, Debug, Default)]
pub struct Daily { pub days: Vec<Day>, pub dividends: Vec<(i64, f64)>, pub splits: Vec<(i64, f64)> }

impl Daily {
    /// 이 답의 가격 단위 = 지금까지 분할 배율의 곱. 가격과 같은 파일에 적어야 지갑이 둘을 어긋나게 읽지 않는다(맞추는 곳 = rust/at-engines/src/equity.rs rebase).
    pub fn unit(&self) -> f64 { self.splits.iter().map(|x| x.1).product() }

    /// 엔진 파일의 봉: 확정된 날까지, 종가 있는 날만. 시가·고가·저가도 종가와 같은 비율로 조정. 시가 0 = 없는 값(그대로 두면 시가 청산이 0 원 체결이 된다). A bar the store has given up is left out here too: both hold the same days.
    fn adjusted(&self, c: &dyn Calendar, now_ms: i64) -> Vec<Day> {
        let last = c.last_done(now_ms);
        self.days.iter().filter(|d| d.day <= last && d.adj > 0.0 && d.close > 0.0 && !given_up(c, d, now_ms)).map(|d| {
            let k = d.adj / d.close;
            Day { open: Some(d.open * k).filter(|x| *x > 0.0).unwrap_or(f64::NAN), high: d.high * k, low: d.low * k, close: d.adj, ..d.clone() }
        }).collect()
    }

    /// 저장소의 봉: 분할을 되돌린 진짜 원가격(그 날 뒤에 있었던 분할의 곱), 거래소가 연 날만, 확정된 것만, since(ms) 부터.
    pub fn raw(&self, s: &dyn Stocks, since: i64, now_ms: i64) -> Res<(Vec<Row>, Vec<Action>)> {
        let c = s.calendar();
        let bar = |d: i64| self.days.binary_search_by_key(&d, |x| x.day).is_ok() || self.days.last().is_none_or(|x| x.day < d);
        if let Some(x) = self.dividends.iter().chain(&self.splits).find(|x| x.0 >= c.day_of(since) && !bar(x.0)) { return Err(format!("a dividend or split is on a day without a bar: {} {}", cal::iso(x.0), x.1)) }
        let at = |v: &[(i64, f64)], d: i64| v.iter().find(|x| x.0 == d).map_or(0.0, |x| x.1);
        let (mut rows, mut acts, last) = (vec![], vec![], c.last_done(now_ms));
        for d in self.days.iter().filter(|d| d.day <= last) {
            let Some((t, _)) = c.session(d.day).filter(|x| x.0 >= since) else { continue };
            if [d.open, d.high, d.low, d.close].iter().all(|x| x.is_nan()) { continue }      // 빈 줄 = 받지 못한 봉. 일부만 빈 줄은 관문이 막는다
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

/// 엔진 파일 둘을 새 답으로 통째로 바꾼다(섞지 않는다 — 한 파일의 가격은 모두 같은 단위여야 한다). 옛 파일과 이어지지 않으면 아무것도 쓰지 않고 오류. 반환 = 일봉 수.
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
        // 가격이 바뀐 배율 = 단위가 바뀐 배율이어야 한다: 분할 기록이 빠진 답이나 가격만 먼저 분할된 답을 쓰면 지갑이 반 토막 난다. 배당 조정은 며칠에 이만큼 바뀌지 않는다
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
    if !y.dividends.is_empty() {      // 배당이 먼저: 가격 파일에 그날이 보이면 배당도 이미 와 있다(day.rs 가 가격 파일을 보고 진행시킨다)
        put(&dir.join(format!("{sym}_div.parquet")), &parquet(vec![("ex_date", day(y.dividends.iter().map(|x| x.0).collect())), ("amount", Arc::new(Float64Array::from_iter_values(y.dividends.iter().map(|x| x.1))))])?)?;
    }
    put(&p, &b)?;
    Ok(rows.len())
}

/// store 가 한 번에 쓰는 봉 수. 일봉 하나가 파일 하나라 첫 등록(10년 치)을 통째로 쓰면 그 20여 초 동안 다른 시리즈의 새 봉이 저장을 기다린다(12-26 전환 때 실측).
pub const PART: usize = 60;
/// A malformed bar this old is not going to be corrected by the source: it is left out and reported, so that it does not hold back every bar after it. A newer one (a source can leave a close empty for hours) may still be: the days before it are stored now, the gate refuses the rest until it is whole.
const GIVEN_UP_MS: i64 = 30 * cal::DAY_MS;
fn given_up(c: &dyn Calendar, d: &Day, now_ms: i64) -> bool {
    c.session(d.day).map_or(d.day * cal::DAY_MS, |x| x.0) < now_ms - GIVEN_UP_MS && gate::malformed([d.open, d.high, d.low, d.close], d.volume.map_or(f64::NAN, |v| v as f64)).is_some()
}
/// 저장소에 아직 없는 확정 봉과 그 구간의 배당·분할을 오래된 것부터 PART 개까지 넣는다(added == PART 면 더 있을 수 있다). seed(ms) = 저장소가 비었을 때 시작.
pub fn store(w: &mut Writer, s: &Series, y: &Daily, seed: i64, now_ms: i64) -> Res<Added> {
    let since = w.last(s)?.map_or(seed, |r| r.open_time + 1);
    let (mut rows, mut acts) = y.raw(stocks(s)?, since, now_ms).map_err(|e| format!("{}: {e}", s.key))?;
    let mut left = vec![];
    rows.retain(|r| gate::defect(s, r, now_ms).filter(|_| r.open_time < now_ms - GIVEN_UP_MS).map(|why| left.push((r.open_time, why))).is_none());
    rows.truncate(rows.iter().position(|r| gate::defect(s, r, now_ms).is_some()).filter(|i| *i > 0).unwrap_or(PART).min(PART));
    left.retain(|x| rows.last().is_none_or(|r| x.0 < r.open_time));
    acts.retain(|a| rows.last().is_some_and(|r| a.open_time <= r.open_time));
    w.add_actions(s, &acts)?;
    let mut out = w.append(s, rows, 0.01, now_ms)?;
    w.settle(s, now_ms)?;
    out.rejected += left.len();
    if let (Some(x), true) = (left.first(), out.why.is_empty()) { out.why = format!("saved without {} old bars that did not pass the gate ({} {} and others)", left.len(), py_naive_str(x.0 * 1000), x.1) }
    Ok(out)
}

fn stocks(s: &Series) -> Res<&'static dyn Stocks> { s.stocks().ok_or_else(|| format!("{}: not a stock series", s.key)) }
/// 답 하나를 엔진 파일(files = 폴더)과 저장소에 함께 쓴다. 한쪽이 막혀도 다른 쪽은 쓴다 — 저장소의 관문이 막은 봉 때문에 주식 엔진이 멈추지 않게, 그 반대도.
pub fn keep(w: &mut Writer, s: &Series, files: Option<&Path>, sym: &str, y: &Daily, seed: i64, now_ms: i64) -> (Res<usize>, Res<Added>) {
    (files.map_or(Ok(0), |d| write_files(stocks(s)?.calendar(), d, sym, y, now_ms)), store(w, s, y, seed, now_ms))
}
