//! 과거 원자료: 받아서 results/lab/llm/raw/ 에 두고(운영 data/ 에는 쓰지 않는다), 본 폴더 data/ 의 봉·펀딩·업비트·환율은 읽기만 한다. 두었던 것도 읽을 때 다시 검사한다.
use crate::data::{funding, load, merge, Bars, No};
use crate::ledger::{iso_ms, replay};
use crate::Res;
use at_jobs::ledger::collect::COINS;
use at_jobs::web::{json, num, Get};
use at_runtime::data::read_daily;
use serde_json::Value;
use std::path::Path;

pub const MIN: i64 = 60_000;
pub const HOUR: i64 = 60 * MIN;
pub const DAY: i64 = 24 * HOUR;
/// 받는 구간(등록 1절): 2026-09-20 ~ 12-27. 미결제약정 파일은 12-26 까지 — 마지막 회차가 12-26 20:02 이고, 12-27 것은 다음 날에야 나온다.
pub const FROM: i64 = 1_789_862_400_000;
pub const TO: i64 = 1_798_333_200_000;
const ROWS: usize = 288;
/// 하루에 이보다 적게 온 파일은 짧은 답이다. 그 위의 빠진 줄은 세어서 말하고, 값을 쓰는 자리가 낡음을 따로 본다.
const ENOUGH: usize = 260;

/// 5분마다의 미결제약정·롱숏 계정 비율·시장가 매수/매도 비율. t = 적힌 시각(ms).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metric { pub t: i64, pub oi: f64, pub ls: f64, pub taker: f64 }
/// 하루 파일 하나(줄 순서가 뒤섞여 있다) → 시간순.
pub fn metrics(csv: &str, sym: &str, day: i64) -> Res<Vec<Metric>> {
    let mut l = csv.lines();
    let head: Vec<&str> = l.next().unwrap_or("").split(',').collect();
    let col = |k: &str| head.iter().position(|h| *h == k).ok_or_else(|| format!("no column {k}"));
    let (t, s, oi, ls, taker) = (col("create_time")?, col("symbol")?, col("sum_open_interest")?, col("count_long_short_ratio")?, col("sum_taker_long_short_vol_ratio")?);
    let mut out = l.map(|r| {
        let v: Vec<&str> = r.split(',').collect();
        let bad = || format!("odd line {r}");
        let n = |i: usize| v.get(i).and_then(|x| x.parse::<f64>().ok()).filter(|x| x.is_finite() && *x > 0.0).ok_or_else(bad);
        let at = at_runtime::replay::parse_iso(&v.get(t).ok_or_else(bad)?.replacen(' ', "T", 1))?.div_euclid(1000);
        if v.get(s) != Some(&sym) || !(day..day + DAY).contains(&at) { return Err(bad()) }
        Ok(Metric { t: at, oi: n(oi)?, ls: n(ls)?, taker: n(taker)? })
    }).collect::<Res<Vec<_>>>()?;
    out.sort_by_key(|m| m.t);
    if let Some(w) = out.windows(2).find(|w| w[0].t == w[1].t) { return Err(format!("the same time twice {}", iso_ms(w[0].t))) }
    if out.len() < ENOUGH { return Err(format!("only {} of {ROWS} lines", out.len())) }
    Ok(out)
}
/// 공포탐욕: (그 값이 나온 시각 ms, 값, 이름) 시간순.
pub type Fear = (i64, i64, String);
pub fn fear(v: &Value) -> Res<Vec<Fear>> {
    let mut l = v["data"].as_array().ok_or("shape of fear and greed")?.iter().map(|d| {
        let (t, x, w) = (num(&d["timestamp"]), num(&d["value"]).filter(|x| (0.0..=100.0).contains(x)), d["value_classification"].as_str().filter(|w| !w.is_empty()));
        t.zip(x).zip(w).map(|((t, x), w)| (t as i64 * 1000, x as i64, w.to_string())).ok_or_else(|| format!("odd fear and greed {d}"))
    }).collect::<Res<Vec<_>>>()?;
    l.sort();
    for t in (FROM..=TO).step_by(DAY as usize) { if !l.iter().any(|x| x.0 == t) { return Err(format!("fear and greed of {} has no value", iso_ms(t))) } }
    Ok(l)
}

/// 종목 하나의 원자료. 봉의 t 는 초, 펀딩·미결제약정은 ms.
#[derive(Clone, Debug)]
pub struct Coin { pub h1: Bars, pub h4: Bars, pub d1: Bars, pub funding: Vec<(i64, f64)>, pub krw: Bars, pub metrics: Vec<Metric> }
impl Coin { pub fn new(h1: Bars, funding: Vec<(i64, f64)>, krw: Bars, metrics: Vec<Metric>) -> Coin { Coin { h4: merge(&h1, 14_400.0), d1: merge(&h1, 86_400.0), h1, funding, krw, metrics } } }
/// 물음 글을 만드는 원자료 전부. coins = COINS 순서, fx = (날, 원/달러 종가).
#[derive(Clone, Debug)]
pub struct Raw { pub coins: Vec<Coin>, pub fear: Vec<Fear>, pub fx: Vec<(i64, f64)> }

fn read(p: &Path) -> Res<String> { std::fs::read_to_string(p).map_err(|e| format!("{}: {e} — first at-lab llm data", p.display())) }
fn days() -> impl Iterator<Item = (i64, String)> { (FROM..TO.div_euclid(DAY) * DAY).step_by(DAY as usize).map(|d| (d, iso_ms(d)[..10].to_string())) }
impl Raw {
    pub fn load(data: &Path, raw: &Path) -> Res<Raw> {
        let no = |e: No| match e { No::NotFor(e) | No::Missing(e) | No::Bad(e) => e };
        let bars = |venue: &str, market: &str, c: &str| Ok::<Bars, String>(load(data, (venue, market, c), "1h", "", TO as f64 / 1000.0).map_err(no)?.sig);
        let coins = COINS.iter().map(|c| {
            let mut m = vec![];
            for (d, name) in days() { let p = raw.join(format!("metrics/{c}/{name}.csv")); m.extend(metrics(&read(&p)?, &format!("{c}USDT"), d).map_err(|e| format!("{}: {e}", p.display()))?) }
            Ok(Coin::new(bars("binance", "perp", c)?, funding(data, "binance", c).map_err(no)?, bars("upbit", "spot", c)?, m))
        }).collect::<Res<Vec<_>>>()?;
        let fear = fear(&serde_json::from_str(&read(&raw.join("fng.json"))?).map_err(|e| format!("fng.json: {e}"))?)?;
        Ok(Raw { coins, fear, fx: read_daily(&data.join("fx/KRW_X_1d.parquet"))? })
    }
}
/// 답을 재는 1분봉과 펀딩. get 은 아직 안 받은 것이 있을 때만 불린다.
pub fn minutes(raw: &Path, get: Get) -> Res<replay::Market> {
    replay::load_coins(&|u| { let (code, body) = get(u)?; if code == 200 { Ok(body.into_bytes()) } else { Err(format!("{u}: HTTP {code} {}", body.chars().take(200).collect::<String>())) } }, &raw.join("1m"), FROM, TO)
}

/// 압축 파일 하나를 받아 푼 글. 시험은 이 자리에 글을 넣는다.
pub type Zip<'a> = &'a dyn Fn(&str) -> Res<String>;
pub fn zip(url: &str) -> Res<String> {
    let p = std::env::temp_dir().join(format!("at-llm-{}.zip", std::process::id()));
    let r = at_ops::run(std::process::Command::new("curl").args(["-q", "-sSf", "--retry", "2", "-m", "60", "--max-filesize", "33554432", "-A", "generic-client", "-o"]).arg(&p).arg(url)).and_then(|_| at_ops::run(std::process::Command::new("unzip").arg("-p").arg(&p)));
    std::fs::remove_file(&p).ok();      // 임시 파일 — 못 받았으면 애초에 없다
    r.map_err(|e| format!("{url}: {e}"))
}
/// 없는 것만 받는다. 검사를 통과한 것만 둔다. → 미결제약정의 (빠진 줄 수, 빠진 줄이 있는 파일 수).
pub fn fetch(raw: &Path, zip: Zip, get: Get) -> Res<(usize, usize)> {
    let (mut gone, mut files) = (0, 0);
    for c in COINS {
        let dir = raw.join("metrics").join(c);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for (d, name) in days() {
            let (p, s) = (dir.join(format!("{name}.csv")), format!("{c}USDT"));
            let new = !p.exists();
            let t = if new { zip(&format!("https://data.binance.vision/data/futures/um/daily/metrics/{s}/{s}-metrics-{name}.zip"))? } else { read(&p)? };
            let n = ROWS - metrics(&t, &s, d).map_err(|e| format!("{s} {name}: {e}"))?.len();
            if new { at_ops::replace(&p, &t)? }
            (gone, files) = (gone + n, files + (n > 0) as usize);
        }
        println!("open interest {c}: {} days", days().count());
    }
    let p = raw.join("fng.json");
    if !p.exists() { let v = json(get, "https://api.alternative.me/fng/?limit=0")?; fear(&v)?; at_ops::replace(&p, &v.to_string())? }
    minutes(raw, get)?;
    Ok((gone, files))
}
