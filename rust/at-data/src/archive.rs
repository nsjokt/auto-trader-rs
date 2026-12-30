//! 지나가면 다시 못 받는 자료(OKX 실정산 펀딩 = 최근 석 달만 줌, 미국 장중 봉 = 1분 7일·5분 59일)와 재생이 읽는 야후 달러/원 일별 — 날마다 받아 옛 파일에 잇는다.
//! 파일 이름·열은 옛 수집(scripts/fetch_exchange_funding.py·collect/us_intraday.py·fetch_fx_history.py) 그대로. 없는 파일은 만들지 않는다 — 폴더를 잘못 연결하면 이력이 둘로 갈라진다.
use crate::{venue::us as cal, door::{Ask, Door}, store::{parquet, put}};
use arrow_array::{ArrayRef, Float64Array, TimestampNanosecondArray};
use at_runtime::{data::{read_cols, Res}, direct::won};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const HOUR: i64 = 3_600_000;
/// 요청 차례를 기다리는 한도 — 급하지 않은 일이라 우리 몫의 절반 안에서 천천히 나간다
const WAIT_MS: i64 = 600_000;
const FUNDING: [&str; 8] = ["ETH", "SOL", "BTC", "XRP", "DOGE", "ADA", "AVAX", "LINK"];
/// LLM 미국 장부와 같은 14종(ETF 4 + 대형주 10)
const STOCKS: [&str; 14] = ["SPY", "QQQ", "IWM", "TLT", "AAPL", "MSFT", "NVDA", "AMZN", "GOOGL", "META", "TSLA", "JPM", "XOM", "LLY"];
/// 주기, 야후가 주는 기간(일), 봉 길이(ms)
const INTRADAY: [(&str, i64, i64); 3] = [("1m", 7, 60_000), ("5m", 59, 300_000), ("1h", 729, HOUR)];

type Rows = Vec<(i64, Vec<f64>)>;
/// 정산은 길어야 8시간마다(우리 8종) — 이보다 벌어지면 빠진 것이다
const FUNDING_GAP: i64 = 9 * HOUR;
/// OKX 가 아직 주는 만큼만 되찾는다(석 달)
const FUNDING_BACK: i64 = 80 * cal::DAY_MS;
const OHLC: [&str; 5] = ["open", "high", "low", "close", "volume"];

/// 옛 파일에 새 줄을 잇는다(같은 시각은 새 값). 시각 = ms. 반환 = 파일의 줄 수.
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

/// 야후 봉 답 → (시각 초, [시·고·저·종·거래량]). 종가가 없는 줄은 뺀다.
fn chart(v: &Value, sym: &str, iv: &str) -> Res<Vec<(i64, Vec<f64>)>> {
    let r = &v["chart"]["result"][0];
    if r["meta"]["symbol"] != sym || r["meta"]["dataGranularity"] != iv { return Err(format!("{sym} {iv}: another answer {} {}", r["meta"]["symbol"], v["chart"]["error"])) }
    let t = r["timestamp"].as_array().ok_or_else(|| format!("{sym} {iv}: empty answer"))?;
    let q = OHLC.map(|c| r["indicators"]["quote"][0][c].as_array().filter(|a| a.len() == t.len()));
    let [Some(o), Some(h), Some(l), Some(c), Some(w)] = q else { return Err(format!("{sym} {iv}: a column is missing or differs in length")) };
    let f = |x: &Value| x.as_f64().unwrap_or(f64::NAN);      // 야후는 없는 값을 null 로 준다 — 빈 칸으로 저장한다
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
        let day = (t + if t % 86_400 == 82_800 { 3600 } else { 0 }).div_euclid(86_400);      // 런던 서머타임 동안 그날의 줄은 전날 23:00 UTC 로 온다
        v.pop();
        ((day + 3).rem_euclid(7) < 5).then_some((day * cal::DAY_MS, v))      // 주말에는 금요일 값이 지금 시각으로 한 줄 더 온다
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
    let last = hole(&old).map(|h| h.0).or(old.last().copied()).unwrap_or(0);      // 지난번에 빈 자리가 남았으면 거기서부터
    let (mut out, mut after, mut seen): (Rows, String, i64) = (vec![], String::new(), i64::MAX);
    loop {
        let u = format!("https://www.okx.com/api/v5/public/funding-rate-history?instId={id}&limit=100{after}");
        let page: Rows = d.ask(&[Ask::of(u)], WAIT_MS, |_, v| {
            let n = |x: &Value| x.as_str().and_then(|s| s.parse::<f64>().ok());
            let one = |x: &Value| Some((n(&x["fundingTime"])? as i64, vec![n(&x["realizedRate"]).or_else(|| n(&x["fundingRate"])).filter(|r| r.abs() < 1.0 && x["instId"] == id.as_str())?]));      // 막 끝난 정산은 실제 값이 아직 비어 있다
            let r = v["data"].as_array().filter(|_| v["code"] == "0").and_then(|a| a.iter().map(one).collect::<Option<Rows>>()).ok_or_else(|| format!("{coin} funding: odd answer shape"));
            (r.is_ok(), r)
        }).pop().ok_or("not asked")??;
        let Some(old) = page.iter().map(|x| x.0).min() else { break };
        out.extend(page);
        if old <= last || old >= seen { break }      // 뒤로 가지 않는 답(같은 쪽 되풀이)도 그만 — 모자라면 아래에서 드러난다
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
    let open = |t: i64| cal::session(cal::ny_day(t)).is_some_and(|(o, c)| (o..c).contains(&t));      // 마감 시각에 종가만 담은 줄이 하나 더 온다
    let rows: Rows = yahoo(d, sym, iv, days, now)?.into_iter().map(|(t, v)| (t * 1000, v)).filter(|(t, _)| open(*t) && t + step <= now).collect();
    let (o, c) = cal::session(cal::last_done(now)).ok_or("the last session is unknown")?;
    let (want, got, end) = ((c - o + step - 1) / step, rows.iter().filter(|r| (o..c).contains(&r.0)).count() as i64, rows.iter().any(|r| r.0 < c && r.0 + step >= c));
    merge(&p, "open_time", &OHLC, true, rows)?;
    if !end || got * 20 < want * 19 { return Err(format!("{sym} {iv}: too few bars of the last session {got}/{want} (what came is saved)")) }      // large symbols, hardly a minute without trades
    Ok(())
}

/// Three daily jobs: (name, how many ms after the start of the day — UTC). Intraday bars come after the market close and the daily bars.
const JOBS: [(&str, i64); 3] = [("USD/KRW", HOUR / 3), ("OKX funding", HOUR / 6), ("US intraday bars", 23 * HOUR)];
/// done = 일마다 마지막으로 한 날, next = 실패했으면 다시 할 시각
#[derive(Default)]
pub struct Archive { pub data: PathBuf, done: [Option<i64>; 3], next: [i64; 3], told: [Option<i64>; 3] }
impl Archive {
    pub fn new(data: PathBuf) -> Self { Archive { data, ..Default::default() } }
    /// 할 때가 된 것을 한다. 하나가 안 되어도 나머지는 받고, 실패는 한 시간 뒤 다시(알림은 하루 한 번). 반환 = 알릴 것.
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
