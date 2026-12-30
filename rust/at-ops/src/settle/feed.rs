//! 재생에 쓸 자료 받기 — 부르는 자리는 이 파일 하나. 받는 일은 at-jobs 가 한다(대조 감시와 같은 코드).
//!   at-jobs replaydata <전략> <시작 날짜>                      그 전략의 봉·펀딩·1분봉·상장 목록을 지금까지
//!   at-jobs replaydata kimp-windows XRP:start:end,…          1-minute bars of the premium pair's transfer windows
//! 거래소에서 다시 받을 수 없는 것(주식 일봉 · 상장 감지 기록 · 증거금 단계표)은 운영 볼륨이 정본이라 컨테이너에서 가져온다.
use super::DAY_US;
use crate::{run, Res};
use at_engines::registry::Feed;
use at_runtime::data::read_cols;
use at_runtime::replay::parse_iso;
use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[cfg(private)]
use crate::private::LOGS;
#[cfg(not(private))]
const LOGS: &[&str] = &[];      // signal logs of private strategies
const MIN: i64 = 60_000_000;

fn fetch(root: &Path, data: &Path, a: &str, b: &str) -> Res<()> {
    let bot = super::run::build(root, "at-jobs")?;
    run(Command::new(bot).args(["replaydata", a, b]).current_dir(root).env("AT_DATA_ROOT", data)).map(|_| ())
}
/// 컨테이너에서 온 파일로 바꾼다. 이력이 더 짧으면 거부 — 통째 복사가 맥의 긴 이력 115개를 잘라 먹은 적이 있다(12-23).
pub fn take(new: &Path, old: &Path) -> Res<()> {
    let io = |e: std::io::Error| format!("{}: {e}", old.display());
    let bars = new.extension().is_some_and(|x| x == "parquet");
    if bars && times(new)?.is_empty() { return Err(format!("{}: the bar file received is empty — not put in place", old.display())) }
    if old.exists() {
        let shorter = if bars {
            let (n, o) = (times(new)?, times(old)?);
            n.len() < o.len() || n.iter().min() > o.iter().min() || n.iter().max() < o.iter().max()
        } else { std::fs::metadata(new).map_err(io)?.len() < std::fs::metadata(old).map_err(io)?.len() };
        if shorter { return Err(format!("{}: what came from operation is shorter than what the Mac has — not written over", old.display())) }
    }
    std::fs::create_dir_all(old.parent().unwrap_or(Path::new("."))).map_err(io)?;
    let tmp = old.with_extension("tmp");
    std::fs::copy(new, &tmp).and_then(|_| std::fs::rename(&tmp, old)).map_err(io)
}
/// 운영 볼륨에서 가져올 파일들(data/ 기준). 주식 종목은 설정의 equity 아래에 있다.
pub fn wanted(cfg: &Value) -> Res<Vec<String>> {
    let mut stocks: Vec<String> = vec![];
    for d in at_engines::registry::strategies().iter().map(|s| &s.decl).filter(|d| d.aux()) {
        let s = &cfg["equity"][d.id];
        let pair = serde_json::json!([s["equity_symbol"], s["bond_symbol"]]);
        stocks.extend(crate::names(if s["symbols"].is_null() { &pair } else { &s["symbols"] }, &format!("symbols of equity.{}", d.id))?);
    }
    let mut seen = std::collections::BTreeSet::new();
    stocks.retain(|s| seen.insert(s.clone()));
    Ok(LOGS.iter().map(|x| x.to_string()).chain(["maint_tiers.json".into()]).chain(stocks.iter().map(|s| format!("ohlcv/{s}_1d.parquet"))).collect())
}
fn pull(data: &Path, cfg: &Value) -> Res<()> {
    let l = wanted(cfg)?;
    let tmp = std::env::temp_dir().join(format!("at_ops_pull_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let r = l.iter().try_for_each(|f| {
        let to = tmp.join(f.replace('/', "_"));
        run(Command::new("docker").args(["cp", "-q", &format!("{}:/app/data/{f}", crate::stack::container("marketdata"))]).arg(&to))?;
        take(&to, &data.join(f))
    });
    std::fs::remove_dir_all(&tmp).ok();      // 임시 폴더
    r
}
/// 하나라도 못 받으면 오류 — 낡은 자료로 결산하지 않는다.
pub fn refresh(root: &Path, data: &Path, cfg: &Value, coins: &[&str], start: &str) -> Res<()> {
    eprintln!("[settlement] fetching stock daily bars and listing records from the operating volume");
    pull(data, cfg)?;
    for s in coins { eprintln!("[settlement] fetching the data of {s}"); fetch(root, data, s, start).map_err(|e| format!("fetching the data failed (to go on with what is there: --no-fetch): {e}"))? }
    Ok(())
}

fn times(f: &Path) -> Res<Vec<i64>> { Ok(read_cols(f, &["open_time"])?.remove(0).i()?.into_iter().map(|t| t.div_euclid(1000)).collect()) }

/// 손절을 1분봉으로 보는 엔진들이 함께 닿는 끝(마이크로초) — 켜진 전략의 설정 종목 파일 가운데 가장 이른 마지막 분 + 1분.
/// Listing-event 1-minute bars are checked per event when the replay spec is made (rust/at-engines/src/inputs.rs).
pub fn minute_end(data: &Path, cfg: &Value) -> Res<Option<i64>> {
    let mut end = None;
    let dirs = at_engines::registry::strategies().iter().filter_map(|s| match s.feed { Some(Feed::Spot { .. }) => Some((s.decl.id, "spot1m")), Some(Feed::Perp) => Some((s.decl.id, "lev1m")), _ => None });
    for (s, dir) in dirs {
        if cfg[s]["enabled"] != true { continue }
        for c in crate::names(&cfg[s]["coins"], &format!("{s}.coins"))? {
            let f = data.join(dir).join(format!("k1m_{c}USDT.parquet"));
            let last = times(&f)?.last().copied().ok_or_else(|| format!("{}: empty file", f.display()))? + MIN;
            end = Some(end.map_or(last, |e: i64| e.min(last)));
        }
    }
    Ok(end)
}

/// 김프 원화 재조정마다 이체 코인 전부의 1분봉이 있어야 하는 구간 가운데 비어 있는 것: (코인, 시작초, 끝초).
/// 업비트는 거래 없는 분에 봉이 없어 줄 수로 못 센다 → 구간 앞·뒤 30분에 줄이 있으면 받은 것으로 본다.
pub fn kimp_holes(data: &Path, trades: &[Value], coins: &[String]) -> Res<Vec<String>> {
    let mut out = vec![];
    for c in coins {
        let files = [format!("{c}_KRW_1m_upbit"), format!("{c}USDT_1m")].map(|n| data.join(format!("ohlcv_kimp_1m/{n}.parquet")));
        let have = files.iter().map(|f| if f.exists() { times(f) } else { Ok(vec![]) }).collect::<Res<Vec<_>>>()?;
        for t in trades.iter().filter(|t| t["engine"].as_str().is_some_and(|e| e.ends_with("rebalance"))) {
            let at = parse_iso(t["closed_at"].as_str().unwrap_or(""))?.div_euclid(MIN) * MIN;
            let (a, b, edge) = (at - 150 * MIN, at + 60 * MIN, 30 * MIN);
            let full = |h: &Vec<i64>| h.iter().any(|t| (a..a + edge).contains(t)) && h.iter().any(|t| (b - edge..b).contains(t));
            if !have.iter().all(full) { out.push(format!("{c}:{}:{}", a / 1_000_000, b / 1_000_000)) }
        }
    }
    Ok(out)
}
pub fn kimp_windows(root: &Path, data: &Path, holes: &[String], jobs: Option<&Path>) -> Res<()> {
    let bot = match jobs { Some(p) => p.to_path_buf(), None => super::run::build(root, "at-jobs")? };
    run(Command::new(bot).args(["replaydata", "kimp-windows", &holes.join(",")]).current_dir(root).env("AT_DATA_ROOT", data)).map(|_| ())
}

/// 자료의 끝이 며칠 전인가 — 받지 않고 돌릴 때 알려 준다.
pub fn age_days(end: i64, now: f64) -> f64 { now / 86_400.0 - end as f64 / DAY_US as f64 }

/// 신호 봉을 시세 저장소의 사본(data/market_snapshot)에서 읽는 전략.
pub fn stored(s: &str) -> bool { at_engines::registry::find(s).and_then(|x| x.feed).is_some_and(Feed::stored) }
/// 그 전략들이 읽는 봉이 함께 닿는 끝(마이크로초). 사본은 하루 한 번(00:15 UTC) 늘어난다 — 안 온 날을 돌면 '판단 없음'으로 지나가고, 이어 돌리기는 그 날을 다시 보지 않는다.
pub fn store_end(data: &Path, cfg: &Value, coins: &[&str]) -> Res<Option<i64>> {
    let mut ends = vec![];
    for s in coins.iter().filter(|s| stored(s)) {
        let v = at_engines::inputs::replay(cfg, data, s, 0.0, 0.0, 0.0)?;
        let specs = match v { Value::Array(l) => l, one => vec![one] };
        ends.extend(at_engines::build_replay(&specs, data)?.1.stores.iter().map(|(k, b)| (format!("{s}: {} {}", k.0, k.1), b.end())));
    }
    earliest(&ends)
}
/// 가장 먼저 끊긴 봉의 끝(밀리초 → 마이크로초). 하나라도 비었으면 모른다.
pub fn earliest(ends: &[(String, Option<i64>)]) -> Res<Option<i64>> {
    let l = ends.iter().map(|(n, e)| e.map(|e| e * 1000).ok_or_else(|| format!("the store copy has no bars of {n}"))).collect::<Res<Vec<_>>>()?;
    Ok(l.into_iter().min())
}
