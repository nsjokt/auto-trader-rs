//! 봉 파일 → 시험용 봉: 찾기 · 읽기 · 검사 · 지문. 후보는 여기서 나온 봉만 본다.
use crate::Res;
use at_runtime::data::{columns, read_cols, read_funding};
use at_runtime::replay::iso_naive;
use std::collections::BTreeSet;
use std::path::Path;

/// 펀딩 정산 간격의 최대 — 마지막 정산 뒤 이만큼까지는 다음 정산이 없다고 볼 수 있다.
const FUND_S: f64 = 8.0 * 3600.0;
const MIN_MS: i64 = 60_000;
const DAY: f64 = 86400.0;
const COLS: [&str; 6] = ["open_time", "open", "high", "low", "close", "volume"];

/// 끝난 봉들(시간순). t = 봉 시작(초), tf = 봉 길이(초). rate = 그 봉이 닫히기 전 마지막 펀딩 정산 요율(현물·정산 전 = NaN).
#[derive(Clone, Debug, Default)]
pub struct Bars { pub tf: f64, pub t: Vec<f64>, pub o: Vec<f64>, pub h: Vec<f64>, pub l: Vec<f64>, pub c: Vec<f64>, pub v: Vec<f64>, pub rate: Vec<f64>, /** 최소 가격 단위(places 가 파일 전체에서 짐작). 0 = 안 잼 */ pub tick: f64 }
impl Bars {
    pub fn places(&self) -> f64 { at_pine::play::places([&self.o, &self.h, &self.l, &self.c].into_iter().flatten()) }
    pub(crate) fn push(&mut self, t: f64, x: [f64; 5]) { self.t.push(t); self.o.push(x[0]); self.h.push(x[1]); self.l.push(x[2]); self.c.push(x[3]); self.v.push(x[4]); }
    pub(crate) fn row(&self, i: usize) -> [f64; 5] { [self.o[i], self.h[i], self.l[i], self.c[i], self.v[i]] }
    /// 첫 봉과 끝 봉 사이에 없는 봉의 수.
    fn gone(&self) -> usize { (((self.t[self.t.len() - 1] - self.t[0]) / self.tf) as usize + 1).saturating_sub(self.t.len()) }
    pub(crate) fn cut(&mut self, n: usize) { for x in [&mut self.t, &mut self.o, &mut self.h, &mut self.l, &mut self.c, &mut self.v, &mut self.rate] { x.truncate(n) } }
}

/// 종목 하나: 신호 봉 + 체결 봉(같을 수 있다). next[k] = 신호 봉 k 다음 시가의 체결 봉 자리, per = 신호 봉 하나의 체결 봉 수.
/// 체결 봉을 따로 쓰면 빠진 시간은 NaN 봉으로 채워 자리 = 시각이다. acc = 그 봉 시작까지 정산된 펀딩 요율의 합.
#[derive(Clone, Debug)]
pub struct Sym { pub sig: Bars, pub path: Bars, pub next: Vec<usize>, pub per: usize, pub acc: Vec<f64>, pub from: f64, pub print: String }

/// 칸을 못 돌리는 까닭: 애초에 안 맞는다 / 자료가 없다 / 자료나 실행이 잘못됐다.
#[derive(Clone, Debug, PartialEq)]
pub enum No { NotFor(String), Missing(String), Bad(String) }

pub fn secs(tf: &str) -> Res<f64> { Ok(match tf { "1h" => 3600.0, "2h" => 7200.0, "4h" => 14400.0, "8h" => 28800.0, "1d" => 86400.0, _ => return Err(format!("unknown interval {tf} (1h·2h·4h·8h·1d)")) }) }

fn file(venue: &str, market: &str, base: &str, tf: &str) -> Option<String> {
    Some(match (venue, market) {
        ("binance", "spot") => format!("ohlcv/{base}USDT_{tf}.parquet"), ("binance", "perp") => format!("futures/{base}USDT_{tf}_fut.parquet"),
        ("upbit", "spot") => format!("ohlcv/{base}_KRW_{tf}_upbit.parquet"), ("okx", "perp") => format!("ohlcv/OKX_{base}_USDT_SWAP_{}.parquet", tf.to_uppercase()),
        ("bybit", "perp") => format!("ohlcv/BYBIT_{base}USDT_{tf}.parquet"), _ => return None,
    })
}

/// 봉 파일 하나를 적힌 그대로. 아직 안 끝난 봉은 뺀다.
fn raw(f: &Path, tf: f64, now: f64) -> Res<Bars> {
    let mut c = read_cols(f, &COLS)?.into_iter();
    let mut next = || c.next().ok_or_else(|| format!("{}: no column", f.display()));
    let t: Vec<f64> = next()?.i().map_err(|e| format!("{}: not one bar, or an empty time ({e})", f.display()))?.into_iter().map(|x| x.div_euclid(1000) as f64 / 1e6).collect();
    let mut b = Bars { tf, t, o: next()?.f()?, h: next()?.f()?, l: next()?.f()?, c: next()?.f()?, v: next()?.f()?, ..Default::default() };
    b.cut(b.t.partition_point(|t| t + tf <= now));
    if b.t.is_empty() { return Err(format!("{}: no closed bar", f.display())) }
    Ok(b)
}
/// 봉의 결함 전부: 시각이 뒤집힘·되풀이·간격이 안 맞음, 이상한 값.
fn faults(b: &Bars) -> Vec<String> {
    let (tf, at) = (b.tf, |t: f64| iso_naive((t * 1e6) as i64));
    let mut out: Vec<String> = b.t.windows(2).filter(|w| w[1] - w[0] < tf || (w[1] - w[0]) % tf != 0.0).map(|w| format!("bar times go back or the gap is wrong {} → {}", at(w[0]), at(w[1]))).collect();
    for i in 0..b.t.len() {
        let [o, h, l, c, v] = b.row(i);
        if !([o, h, l, c].iter().all(|x| x.is_finite() && *x > 0.0) && v.is_finite() && v >= 0.0 && h >= o.max(c) && l <= o.min(c)) { out.push(format!("odd values in bar {} {:?}", at(b.t[i]), b.row(i))) }
    }
    out
}
/// 봉 파일 하나. 비었거나 결함이 하나라도 있으면 오류 — 고쳐 읽지 않는다.
fn read(f: &Path, tf: f64, now: f64) -> Res<Bars> {
    let mut b = raw(f, tf, now)?;
    if let Some(e) = faults(&b).first() { return Err(format!("{}: {e}", f.display())) }
    b.tick = b.places();
    Ok(b)
}

/// 더 짧은 봉을 합친다(UTC 경계). 다 찬 묶음만.
pub fn merge(b: &Bars, tf: f64) -> Bars {
    let (mut out, need, mut i) = (Bars { tf, tick: b.tick, ..Default::default() }, (tf / b.tf) as usize, 0);
    while i < b.t.len() {
        let t = (b.t[i] / tf).floor() * tf;
        let n = b.t[i..].iter().take_while(|x| **x < t + tf).count();
        let g: Vec<[f64; 5]> = (i..i + n).map(|k| b.row(k)).filter(|x| !x[0].is_nan()).collect();
        if g.len() == need { out.push(t, [g[0][0], g.iter().map(|x| x[1]).fold(f64::MIN, f64::max), g.iter().map(|x| x[2]).fold(f64::MAX, f64::min), g[need - 1][3], g.iter().map(|x| x[4]).sum()]) }
        i += n;
    }
    out
}

/// 그 주기 파일이 없으면(또는 종가만 있으면) 합칠 수 있는 더 짧은 봉.
fn find(data: &Path, venue: &str, market: &str, base: &str, tf: &str) -> Result<(String, f64), No> {
    let want = secs(tf).map_err(No::Bad)?;
    for (k, s) in [(tf, want), ("1h", 3600.0), ("4h", 14400.0)] {
        let Some(f) = file(venue, market, base, k).filter(|f| s <= want && data.join(f).exists()) else { continue };
        let have = columns(&data.join(&f)).map_err(No::Bad)?;
        if COLS.iter().all(|c| have.iter().any(|h| h == c)) { return Ok((f, s)) }
    }
    Err(No::Missing(format!("{venue}/{market} {base} no {tf} bars (nor shorter ones)")))
}

/// 무기한의 펀딩 이력(ms, 요율) — 자기 이력이 시작하기 전은 binance 것.
pub(crate) fn funding(data: &Path, venue: &str, base: &str) -> Result<Vec<(i64, f64)>, No> {
    let (real, all) = (data.join(format!("futures/{}_{base}USDT_funding.parquet", venue.to_uppercase())), data.join(format!("futures/{base}USDT_funding_full.parquet")));
    if !all.exists() || (venue != "binance" && !real.exists()) { return Err(No::Missing(format!("{venue} {base} no funding history"))) }
    let fund = read_funding(&real, &all).map_err(|e| No::Bad(format!("{venue} {base} funding history: {e}")))?;
    if fund.is_empty() { return Err(No::Bad(format!("{venue} {base} the funding history is empty"))) }
    if let Some(w) = fund.windows(2).find(|w| !(MIN_MS..=FUND_S as i64 * 1000 + MIN_MS).contains(&(w[1].0 - w[0].0))) { return Err(No::Bad(format!("{venue} {base} the funding history overlaps or has a hole: {} → {}", iso_naive(w[0].0 * 1000), iso_naive(w[1].0 * 1000)))) }
    Ok(fund)
}

/// 종목 하나를 읽는다. path = 체결에 쓸 봉 주기("" = 신호 봉 그대로) — 있으면 신호 봉도 그 봉을 합쳐 만든다. now 뒤에 끝나는 봉은 뺀다.
pub fn load(data: &Path, (venue, market, base): (&str, &str, &str), tf: &str, path: &str, now: f64) -> Result<Sym, No> {
    let (f, step) = find(data, venue, market, base, if path.is_empty() { tf } else { path })?;
    let (raw, want) = (read(&data.join(&f), step, now).map_err(No::Bad)?, secs(tf).map_err(No::Bad)?);
    let bytes = std::fs::read(data.join(&f)).map_err(|e| No::Bad(format!("{f}: {e}")))?;
    let mut print = format!("{f} {} bars last {} sha1 {}", raw.t.len(), iso_naive((raw.t[raw.t.len() - 1] * 1e6) as i64), &at_ops::settle::sha1(&bytes).map_err(No::Bad)?[..12]);
    let mut fund = vec![];
    if market == "perp" {
        fund = funding(data, venue, base)?;
        print += &format!(" · funding {} times last {}{}", fund.len(), iso_naive(fund[fund.len() - 1].0 * 1000), if venue == "binance" { "" } else { " (binance's before its own history starts)" });
    }
    let gone = raw.gone();
    if gone > 0 { print += &format!(" · missing bars {gone}") }
    build(raw, want, !path.is_empty(), &fund, print)
}

/// 읽은 봉 → 신호 봉과 체결 봉.
pub fn build(mut raw: Bars, tf: f64, split: bool, fund: &[(i64, f64)], print: String) -> Result<Sym, No> {
    let step = raw.tf;
    if let Some(x) = fund.last() { let z = x.0 as f64 / 1000.0; raw.cut(raw.t.partition_point(|t| t + step <= (z / 3600.0).floor() * 3600.0 + FUND_S)) }      // 정산 이력이 끝난 뒤를 펀딩 0 으로 치지 않는다
    let mut sig = if tf > step { merge(&raw, tf) } else { raw.clone() };
    if sig.t.len() < 2 { return Err(No::Bad(format!("{print}: only {} usable bars", sig.t.len()))) }
    let before = |t: f64, same: bool| fund.partition_point(|x| { let s = x.0 as f64 / 1000.0; s < t || (same && s == t) });
    sig.rate = sig.t.iter().map(|t| match before(t + tf, false) { 0 => f64::NAN, n => fund[n - 1].1 }).collect();
    let mut path = if split { Bars { tf: step, ..Default::default() } } else { sig.clone() };
    if split {
        for i in 0..raw.t.len() {
            while path.t.last().is_some_and(|t| t + step < raw.t[i]) { path.push(raw.t[0] + path.t.len() as f64 * step, [f64::NAN; 5]) }
            path.push(raw.t[i], raw.row(i));
        }
    }
    let next = (0..sig.t.len()).map(|k| if split { ((sig.t[k] + tf - path.t[0]) / step) as usize } else { k + 1 }).collect();
    let sums: Vec<f64> = std::iter::once(0.0).chain(fund.iter().scan(0.0, |a, x| { *a += x.1; Some(*a) })).collect();
    let acc = path.t.iter().map(|t| sums[before(*t, true)]).collect();
    Ok(Sym { sig, next, per: if split { (tf / step) as usize } else { 1 }, acc, from: fund.first().map_or(f64::MIN, |x| x.0 as f64 / 1000.0 - FUND_S), path, print })
}

impl Sym {
    /// [첫 봉 시작, 마지막 봉 끝).
    pub fn span(&self) -> (f64, f64) { (self.path.t[0].max(self.from), self.path.t[self.path.t.len() - 1] + self.path.tf) }
    /// z 까지 끝난 봉만 — 신호도 그 뒤를 못 본다.
    pub fn until(&self, z: f64) -> Sym {
        let (mut s, end) = (self.clone(), |b: &Bars| b.t.partition_point(|t| t + b.tf <= z));
        let (a, b) = (end(&s.sig), end(&s.path));
        s.sig.cut(a);
        s.next.truncate(a);
        s.path.cut(b);
        s.acc.truncate(b);
        s
    }
}

// ── 자료 점검(at-lab data) — 칸이 읽을 파일을 위와 같은 규칙으로 미리 본다 ──
const PLACES: [(&str, &str); 5] = [("binance", "spot"), ("binance", "perp"), ("upbit", "spot"), ("okx", "perp"), ("bybit", "perp")];
const TFS: [&str; 5] = ["1h", "2h", "4h", "8h", "1d"];
/// 종목을 안 고르면 이 셋의 끝만 판정한다 — 나머지에는 상장폐지로 멈춘 파일이 섞여 있다(값 결함은 모두 본다).
const WATCH: [&str; 3] = ["BTC", "ETH", "SOL"];
/// 자료의 끝이 이만큼(일) 지나면 낡음. 옛 자료 장부(보관 가지 core/data_catalog.py max_age_d)의 값.
fn limit(venue: &str, market: &str) -> f64 { if venue == "okx" || (venue, market) == ("binance", "spot") { 2.0 } else { 7.0 } }
const FUND_LIMIT: f64 = 3.0;

/// 점검한 파일 하나. file = 실제로 읽을 파일(더 짧은 봉일 수 있다), end = 마지막 봉의 끝·마지막 정산(초, 모르면 NaN), cut = 끝 봉이 닫히기 전에 저장돼 값이 덜 찼다(다음 받기가 고친다 — 실패로 세지 않고 말만 한다), judged = 낡음·없음도 실패로 세나.
#[derive(Clone, Debug)]
pub struct Item { pub place: String, pub base: String, pub file: String, pub end: f64, pub gone: usize, pub state: &'static str, pub why: String, pub cut: bool, pub judged: bool }
impl Item { pub fn fails(&self) -> bool { self.state == "defect" || self.judged && self.state != "ok" } }

/// 빈 목록 = 전부. 종목을 고르면 그 종목만, 전부 판정한다.
pub fn check(data: &Path, [venues, markets, bases, tfs]: [&[String]; 4], workers: usize, now: f64) -> Res<Vec<Item>> {
    for (l, all) in [(venues, PLACES.map(|p| p.0).to_vec()), (markets, PLACES.map(|p| p.1).to_vec()), (tfs, TFS.to_vec())] { if let Some(x) = l.iter().find(|x| !all.contains(&x.as_str())) { return Err(format!("unknown exchange, market or interval {x:?}")) } }
    let on = |l: &[String], x: &str| l.is_empty() || l.iter().any(|y| y == x);
    let mut names = vec![];
    for d in ["ohlcv", "futures"] { names.extend(at_ops::ls(&data.join(d))?.iter().map(|p| format!("{d}/{}", p.file_name().unwrap_or_default().to_string_lossy()))) }
    // 이 모양의 파일이 있는 종목 + 판정할 종목
    let who = |shape: String| -> BTreeSet<String> {
        if !bases.is_empty() { return bases.iter().cloned().collect() }
        let (a, z) = shape.split_once('*').unwrap_or_default();
        names.iter().filter_map(|n| n.strip_prefix(a)?.strip_suffix(z)).filter(|b| !b.is_empty() && b.bytes().all(|c| c.is_ascii_alphanumeric())).chain(WATCH).map(String::from).collect()
    };
    let mut jobs = vec![];
    for (v, m) in PLACES.into_iter().filter(|p| on(venues, p.0) && on(markets, p.1)) {
        for tf in TFS.into_iter().filter(|t| on(tfs, t)) { jobs.extend(who(file(v, m, "*", tf).unwrap_or_default()).into_iter().map(|b| (v, m, tf, b))) }
        if m == "perp" { jobs.extend(who(if v == "binance" { "futures/*USDT_funding_full.parquet".into() } else { format!("futures/{}_*USDT_funding.parquet", v.to_uppercase()) }).into_iter().map(|b| (v, m, "funding", b))) }
    }
    if jobs.is_empty() { return Err("no data to look at — check exchange and market".into()) }
    Ok(crate::matrix::spread("data check", workers, &jobs, |(v, m, tf, b)| {
        let mut i = Item { place: format!("{v}/{m} {tf}"), base: b.clone(), file: String::new(), end: f64::NAN, gone: 0, state: "ok", why: String::new(), cut: false, judged: !bases.is_empty() || WATCH.contains(&b.as_str()) };
        let look = |i: &mut Item| -> Result<f64, No> {
            if *tf == "funding" { i.file = if *v == "binance" { format!("futures/{b}USDT_funding_full.parquet") } else { format!("futures/{}_{b}USDT_funding.parquet", v.to_uppercase()) }; i.end = funding(data, v, b)?.last().map_or(f64::NAN, |x| x.0 as f64 / 1000.0); return Ok(FUND_LIMIT) }
            let (f, step) = find(data, v, m, b, tf)?;
            i.file = f;
            let bars = raw(&data.join(&i.file), step, now).map_err(No::Bad)?;
            (i.end, i.gone) = (bars.t[bars.t.len() - 1] + step, bars.gone());
            let saved = data.join(&i.file).metadata().and_then(|m| m.modified()).map_err(|e| No::Bad(format!("{}: unknown when it was saved {e}", i.file)))?;
            i.cut = saved < std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(i.end.max(0.0));
            let l = faults(&bars);
            if let Some(e) = l.first() { return Err(No::Bad(format!("{} places, the first = {e}", l.len()))) }
            Ok(limit(v, m))
        };
        match look(&mut i) {
            Ok(days) if now - i.end <= days * DAY => {}
            Ok(days) => (i.state, i.why) = ("stale", format!("{:.1} days old (limit {days} days)", (now - i.end) / DAY)),
            Err(No::Bad(w)) => (i.state, i.why) = ("defect", w),
            Err(No::Missing(w) | No::NotFor(w)) => (i.state, i.why) = ("none", w),
        }
        i
    }))
}

/// 낡은 파일과 끝 봉이 덜 찬 파일(판정하는 것)을 거래소에서 이어 받는다. 반환 = 못 받은 까닭. 값이 바뀐 옛 봉은 말한다 — 그 자료로 잰 옛 결과가 달라진다.
pub fn fetch(data: &Path, l: &[Item], get: at_jobs::web::Get, pause: std::time::Duration, now: f64) -> Vec<String> {
    let old: BTreeSet<&str> = l.iter().filter(|i| i.judged && (i.state == "stale" || i.cut)).map(|i| i.file.as_str()).collect();
    let src = at_jobs::replay_data::Src { data, now: (now * 1000.0) as i64, get, pause };
    old.into_iter().filter_map(|f| match src.file(f) {
        Err(e) => Some(format!("{f}: {e}")),
        Ok(x) => { println!("fetched {f}{}", x.first().map_or(String::new(), |t| format!(" · ⚠️ {} stored bars differed from the exchange and were replaced (the first {})", x.len(), iso_naive(t * 1000)))); None }
    }).collect()
}

/// 판정하는 파일과 결함은 한 줄씩, 나머지는 자리마다 한 줄로.
pub fn table(l: &[Item]) -> String {
    let mut out = "| place | symbol | end (UTC) | missing bars | verdict | file read · why |\n|---|---|---|---|---|---|\n".to_string();
    for g in l.chunk_by(|a, b| a.place == b.place) {
        for i in g.iter().filter(|i| i.judged || i.fails()) {
            out += &format!("| {} | {} | {} | {} | {} | {} |\n", i.place, i.base, if i.end.is_finite() { iso_naive((i.end * 1e6) as i64)[..16].to_string() } else { "unknown".into() }, i.gone, i.state, [i.file.as_str(), &i.why, if i.cut { "the last bar was saved before it closed" } else { "" }].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "));
        }
        let rest: Vec<&Item> = g.iter().filter(|i| !i.judged && !i.fails()).collect();
        if !rest.is_empty() { out += &format!("| {} | {} others | | {} | ok {} · stale {} · none {} | the end is not judged · last bar saved before it closed {} |\n", g[0].place, rest.len(), rest.iter().map(|i| i.gone).sum::<usize>(), rest.iter().filter(|i| i.state == "ok").count(), rest.iter().filter(|i| i.state == "stale").count(), rest.iter().filter(|i| i.state == "none").count(), rest.iter().filter(|i| i.cut).count()) }
    }
    out
}
