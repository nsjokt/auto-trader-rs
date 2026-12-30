//! 적힌 판단을 시세 위에서 다시 돌린다. 체결·청산·비용은 도는 장부의 함수(at-jobs 의 book·us) 그대로이고, 회차마다 파일에 적는 일만 없다 — 이동 재생이 수백 번이라 적으면 몇 시간이 걸린다. 시험이 run_cycle·run_session 이 적은 장부와 견준다.
use super::{cycle_ms, iso_ms};
use crate::Res;
use at_jobs::ledger::book::{apply, bar_j, settle, Bar, Book, Event, M};
use at_jobs::ledger::collect::{ask, minute_bars, Fetch, COINS, FAPI};
use at_jobs::ledger::js::{self, J};
use at_jobs::ledger::{exit_record, us};
use at_data::venue::us as cal;
use std::path::Path;

const DAY: i64 = 86_400_000;

/// 판정에 쓰는 시세: 코인 = 1분봉과 펀딩, 미국 = 일봉.
#[derive(Default)]
pub struct Market { pub bars: Vec<(String, Vec<Bar>)>, pub funding: Vec<(String, Vec<(i64, f64)>)> }
impl Market {
    fn all(&self, c: &str) -> &[Bar] { self.bars.iter().find(|x| x.0 == c).map_or(&[], |x| &x.1) }
    /// [a, b) 의 봉
    pub fn cut(&self, c: &str, a: i64, b: i64) -> &[Bar] { let v = self.all(c); let i = v.partition_point(|x| x.0 < a); &v[i..v.partition_point(|x| x.0 < b).max(i)] }
    pub fn open(&self, c: &str, t: i64) -> Option<f64> { self.cut(c, t, t + 1).first().map(|b| b.1[0]) }
    /// (a, b] 에 정산된 펀딩률의 합
    pub fn rate(&self, c: &str, a: i64, b: i64) -> Res<f64> {
        let v = &self.funding.iter().find(|x| x.0 == c).ok_or_else(|| format!("{c}: no funding data"))?.1;
        Ok(v.iter().filter(|x| x.0 > a && x.0 <= b).map(|x| x.1).sum())
    }
}

/// 안건 A 의 거절 규칙이 한 일.
#[derive(Default, Debug, PartialEq)]
pub struct Blocked { pub entries: i64, pub close_only: i64 }
/// 안건 A(docs/2026-12-27-m98-rule-a-prereg.md §2): 확신도 1 은 안 들어가고, 들어갈 때보다 확신이 낮은 뒤집기는 닫기만 한다. held = 들고 있는 (방향, 들어갈 때의 확신도).
pub fn rule_a(held: Option<(i64, i64)>, dec: J, n: &mut Blocked) -> Res<J> {
    let want = match dec.get("direction").and_then(J::s) { Some("long") => 1, Some("short") => -1, _ => return Ok(dec) };      // flat 과 실패한 판단은 M61 그대로
    let sure = dec.int("confidence")?;
    let ok = match held { Some((d, _)) if d == want => true, Some((_, at)) => sure > 1 && sure >= at, None => sure > 1 };
    if ok { return Ok(dec) }
    if held.is_some() { n.close_only += 1 } else { n.entries += 1 }
    Ok(dec.with("direction", "flat").with("mode", "flat"))
}

/// 회차별 판단(실패·빠짐 = 빈 객체). k = 판단만 뒤로 미는 회차 수.
pub type Seq = [(i64, J)];
fn decision(seq: &Seq, i: usize, k: usize, c: &str) -> J { seq[(i + k) % seq.len()].1.get(c).cloned().unwrap_or(J::Null) }

/// 코인 장부 재생 → 청산 줄. 판단은 회차 시작 3분 뒤에 끝난 것으로 보고 그다음 분 시가에 체결한다(등록 때 정한 재생의 시각).
pub fn coins(seq: &Seq, k: usize, m: &Market, mut rule: Option<&mut Blocked>) -> Res<Vec<J>> {
    let (mut book, mut out): (Book, Vec<J>) = (vec![], vec![]);
    let fund = |c: &str, a: i64, b: i64| m.rate(c, a, b);
    for (i, (cycle, _)) in seq.iter().enumerate() {
        let (t, name) = (cycle.div_euclid(M) * M + 4 * M, iso_ms(*cycle));
        for (c, p) in std::mem::take(&mut book) {
            match settle(&p, m.cut(&c, p.entry_ms, t), t)? { Ok(q) => book.push((c, q)), Err(x) => out.push(exit_record(&p, &x, &name, &fund)) }
        }
        let mut dec = vec![];
        for c in COINS {
            let mut d = if m.open(c, t).is_some() { decision(seq, i, k, c) } else { J::Null };
            if let Some(n) = rule.as_deref_mut() { d = rule_a(book.iter().find(|x| x.0 == c).map(|x| (x.1.dir, x.1.confidence)), d, n)? }
            dec.push((c.to_string(), d));
        }
        for e in apply(&mut book, &J::Obj(dec), &|c| m.open(c, t), t)? { if let Event::Close(p, x) = e { out.push(exit_record(&p, &x, &name, &fund)) } }
    }
    if out.iter().any(|x| x.get("funding_missing") != Some(&false.into())) { return Err("replay: some exits have no funding data and count it as 0".into()) }
    Ok(out)
}
/// 미국 장부 재생: D 의 판단은 다음 거래일 시가에. 그날 회차가 없으면 그 판단은 버린다.
pub fn us(seq: &Seq, k: usize, m: &Market) -> Res<Vec<J>> {
    let (mut book, mut out, mut wait): (Book, Vec<J>, Option<(i64, J)>) = (vec![], vec![], None);
    for (i, (d, _)) in seq.iter().enumerate() {
        let name = cal::iso(d.div_euclid(DAY));
        let unseen: Vec<String> = book.iter().map(|x| x.0.clone()).filter(|c| m.open(c, *d).is_none()).collect();
        if let Some((_, dec)) = wait.take().filter(|w| w.0 == *d) {
            let dec = J::Obj(dec.obj().iter().map(|(c, x)| (c.clone(), if m.open(c, *d).is_some() { x.clone() } else { J::Null })).collect());
            for e in apply(&mut book, &dec, &|c| m.open(c, *d), *d)? { if let Event::Close(p, x) = e { out.push(us::exit(&p, &x, &name)) } }
        }
        for (c, p) in std::mem::take(&mut book) {
            match us::settle_daily(&p, m.cut(&c, p.entry_ms, d + 1), *d)? { Ok(q) => book.push((c, q)), Err(x) => out.push(us::exit(&p, &x, &name)) }
        }
        let next = (d.div_euclid(DAY) + 1..).find(|x| cal::is_trading_day(*x)).ok_or("no next trading day")?;
        wait = Some((next * DAY, J::Obj(us::SYMBOLS.iter().map(|c| (c.to_string(), if unseen.iter().any(|u| u == c) { J::Null } else { decision(seq, i, k, c) })).collect())));
    }
    Ok(out)
}

// ── 시세 받기 ──
/// 한 번 받은 것은 cache 에 두고 다시 쓴다(판정 입력의 지문을 남긴다). 검사를 통과한 것만 두고, 두었던 것도 읽을 때 다시 검사한다.
fn kept<T>(p: &Path, get: &dyn Fn() -> Res<J>, read: &dyn Fn(&J) -> Res<T>) -> Res<T> {
    let e = |e: String| format!("{}: {e}", p.display());
    if !p.exists() { let j = get()?; read(&j).map_err(e)?; at_ops::replace(p, &j.compact())? }
    js::parse(&std::fs::read_to_string(p).map_err(|x| e(x.to_string()))?).and_then(|j| read(&j)).map_err(e)
}
fn rows(j: &J) -> Res<Vec<Bar>> {
    let v = j.arr().iter().map(|r| { let r = r.arr(); let mut b = [0.0; 5]; for (i, x) in b.iter_mut().enumerate() { *x = r.get(i + 1).and_then(J::n).ok_or("shape of a bar")? } Ok((r.first().and_then(J::i).ok_or("time of a bar")?, b)) }).collect::<Res<Vec<Bar>>>()?;
    match v.iter().find(|(_, x)| !(x[..4].iter().all(|x| x.is_finite() && *x > 0.0) && x[1] >= x[2])) { Some(b) => Err(format!("odd bar {}", iso_ms(b.0))), None => Ok(v) }
}
/// 1분봉이 [a, b) 를 빈틈없이 덮나. 빠진 분을 '손절에 안 걸림' 으로 세지 않는다.
fn minutes(j: &J, a: i64, b: i64) -> Res<Vec<Bar>> {
    let v = rows(j)?;
    if let Some(t) = (a..b).step_by(M as usize).zip(v.iter().map(|x| Some(x.0)).chain(std::iter::repeat(None))).find(|(t, x)| Some(*t) != *x).map(|x| x.0) { return Err(format!("{} has no 1-minute bars", iso_ms(t))) }
    if v.last().is_some_and(|x| x.0 >= b) { return Err("1-minute bars go past the end".into()) }
    Ok(v)
}
/// 펀딩이 (a, b] 에 적어도 8시간마다 있나.
fn payments(j: &J, a: i64, b: i64) -> Res<Vec<(i64, f64)>> {
    let v = j.arr().iter().map(|r| match r.arr() { [t, x] => t.i().zip(x.n().filter(|x| x.is_finite())).ok_or_else(|| format!("odd funding {}", r.dumps())), _ => Err(format!("shape of the funding {}", r.dumps())) }).collect::<Res<Vec<_>>>()?;
    let mut last = a;
    for t in v.iter().map(|x| x.0).chain([b]) { if t < last || t - last > 8 * 60 * M + M { return Err(format!("funding after {} is empty or out of order", iso_ms(last))) } last = t }
    Ok(v)
}
/// [a, b) 의 1분봉과 펀딩을 바이낸스 선물에서.
pub fn load_coins(get: Fetch, cache: &Path, a: i64, b: i64) -> Res<Market> {
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let mut m = Market::default();
    for c in COINS {
        m.bars.push((c.into(), kept(&cache.join(format!("{c}_{a}_{b}.json")), &|| Ok(J::Arr(minute_bars(get, c, a, b)?.iter().map(bar_j).collect())), &|j| minutes(j, a, b))?));
        m.funding.push((c.into(), kept(&cache.join(format!("{c}_funding_{a}_{b}.json")), &|| {
            let (mut out, mut s) = (vec![], a);
            loop {
                let r = ask(get, &format!("{FAPI}/fapi/v1/fundingRate?symbol={c}USDT&startTime={s}&endTime={b}&limit=1000"))?;
                for x in r.arr() { out.push(J::Arr(vec![x.int("fundingTime")?.into(), x.get("fundingRate").ok_or("shape of the funding")?.float()?.into()])) }
                match r.arr().last() { Some(x) if r.arr().len() == 1000 => s = x.int("fundingTime")? + 1, _ => return Ok(J::Arr(out)) }
            }
        }, &|j| payments(j, a, b))?));
    }
    Ok(m)
}
/// 첫 회차 날부터 절단 날까지의 일봉(날의 UTC 자정 ms). 거래일이 하루라도 빠지면 오류.
pub fn load_us(get: Fetch, cache: &Path, a: i64, b: i64) -> Res<Market> {
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let (a, b) = (a.div_euclid(DAY), b.div_euclid(DAY));
    let mut m = Market::default();
    for s in us::SYMBOLS {
        m.bars.push((s.into(), kept(&cache.join(format!("{s}_{}_{}.json", cal::iso(a), cal::iso(b))), &|| Ok(J::Arr(us::daily_bars(get, s, a, b).iter().map(bar_j).collect())), &|j| {
            let v = rows(j)?;
            match (a..=b).filter(|d| cal::is_trading_day(*d)).find(|d| !v.iter().any(|x| x.0 == d * DAY)) { Some(d) => Err(format!("{} has no daily bars", cal::iso(d))), None => Ok(v) }
        })?));
    }
    Ok(m)
}
/// 회차별 판단. 쓸 판단이 나온 회차(ok·partial)만 — 나머지는 실패로 둔다.
pub fn seq(js: &[J]) -> Res<Vec<(i64, J)>> {
    let v = js.iter().map(|j| Ok((cycle_ms(j.str("cycle")?)?, if super::judged(j) { j.get("decisions").cloned().ok_or("a decision line has no decisions")? } else { J::Obj(vec![]) }))).collect::<Res<Vec<_>>>()?;
    if v.windows(2).any(|w| w[1].0 <= w[0].0) { return Err("the cycles are not in time order".into()) }      // going back would close an old holding at the price of a far day
    Ok(v)
}
