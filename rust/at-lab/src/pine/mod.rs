//! 옮긴 Pine 스크립트와 후보 틀을 잇는다. 스크립트 = 이 폴더의 생성물(at-lab import 가 쓴다), 후보 = candidates/ 의 얇은 파일.
//! strategy() 는 자기 체결(at_pine::broker)을 그대로 거래로, indicator() 는 고른 plot 의 조건을 신호로.
//! 수수료는 at-lab 의 비용만 뺀다(스크립트에 적힌 수수료는 수량 계산에만 쓰인다). 한 포지션 = 한 거래: 나눠 사고판 것은 가장 컸던 명목으로 나눈 수익률.
use crate::data::Bars;
use crate::sim::{Fill, Signals};
use at_pine::broker::{Broker, Trade};
use at_pine::rt::{resample, run, Feed, Script, Sym};
use at_pine::Bar;
use std::rc::Rc;

pub mod import;
// 아래로 옮긴 생성물 — at-lab import 가 한 줄씩 적는다

/// 이 종목의 봉뿐이다. 더 긴 주기는 합쳐 만들고, 다른 종목을 부르면 멈춘다.
struct Own { id: String, chart: Vec<Bar> }
impl Feed for Own {
    fn bars(&self, sym: &str, tf: &str) -> Result<Vec<Bar>, String> {
        if sym != self.id { return Err(format!("다른 종목({sym})을 부른다 — 후보 시험은 한 종목의 봉만 준다")) }
        Ok(resample(&self.chart, tf))
    }
}
fn play<A: Script>(b: &Bars, make: impl FnOnce(Sym, &str, Rc<dyn Feed>) -> A) -> Result<(A, Vec<f64>), String> {
    let chart: Vec<Bar> = (0..b.t.len()).map(|i| Bar { t: b.t[i] * 1000.0, o: b.o[i], h: b.h[i], l: b.l[i], c: b.c[i], v: b.v[i] }).collect();
    let tf = if b.tf >= 86400.0 { format!("{}D", b.tf / 86400.0) } else { format!("{}", b.tf / 60.0) };
    let id = "LAB:COIN".to_string();
    run(|| Ok(make(Sym::new(&id, if b.tick > 0.0 { b.tick } else { b.places() }, 1e-8), &tf, Rc::new(Own { id: id.clone(), chart: chart.clone() }))), &chart)
}
/// strategy() 스크립트의 체결 → 거래.
pub fn fills<A: Script>(b: &Bars, make: impl FnOnce(Sym, &str, Rc<dyn Feed>) -> A) -> Signals {
    match play(b, make) {
        Ok((s, _)) => match b.c.last() { Some(c) => Signals { fills: Some(positions(&s.broker().closed, &s.broker().open, *c)), inside: inside(b, s.broker()), ..Default::default() }, None => Signals::default() },
        Err(stop) => Signals { stop, ..Default::default() },
    }
}
/// 봉 안의 선에서 닫은 거래의 수 — 청산가가 그 봉의 시가도 종가도 아니다(스크립트에 적힌 시장가 미끄러짐만큼은 시가·종가로 본다).
fn inside(b: &Bars, k: &Broker) -> usize {
    let slip = k.c.slip * k.c.tick;
    k.closed.iter().filter(|t| [b.o[t.exit_bar as usize], b.c[t.exit_bar as usize]].iter().all(|x| { let d = (t.exit - x).abs(); d > x * 1e-9 && !(slip > 0.0 && (d - slip).abs() <= k.c.tick * 0.51) })).count()
}
/// 포지션이 0 에서 0 까지(또는 뒤집힐 때까지)를 한 거래로 묶는다. last = 마지막 종가(열린 것의 평가).
pub fn positions(closed: &[Trade], open: &[Trade], last: f64) -> Vec<Fill> {
    // (진입 봉, 청산 봉, 방향, 양, 진입가, 청산가, 포지션 번호)
    let mut lots: Vec<(usize, Option<usize>, f64, f64, f64, f64, u64)> = closed.iter().map(|t| (t.entry_bar as usize, Some(t.exit_bar as usize), t.dir, t.qty, t.entry, t.exit, t.pos)).chain(open.iter().map(|t| (t.entry_bar as usize, None, t.dir, t.qty, t.entry, last, t.pos))).collect();
    lots.sort_by_key(|l| (l.6, l.0, l.1.unwrap_or(usize::MAX)));
    let mut out = vec![];
    for g in lots.chunk_by(|a, b| a.6 == b.6) {
        let (side, end) = (g[0].2, g.iter().map(|l| l.1).collect::<Option<Vec<_>>>().and_then(|v| v.into_iter().max()));
        let (qty, paid) = g.iter().fold((0.0, 0.0), |a, l| (a.0 + l.3, a.1 + l.3 * l.4));
        // 가장 컸던 명목: 진입하는 봉마다 그때 들고 있던 것
        let most = g.iter().map(|l| g.iter().filter(|m| m.0 <= l.0 && m.1.is_none_or(|e| e >= l.0)).map(|m| m.3 * m.4).sum::<f64>()).fold(0.0, f64::max);
        let won: f64 = g.iter().map(|l| side * l.3 * (l.5 - l.4)).sum();
        let (one, avg) = (g.len() == 1, paid / qty);
        let r = side * won / most;
        out.push(Fill { side: side as i8, entry: (g[0].0, if one { g[0].4 } else if end.is_some() { avg } else { last / (1.0 + r) }), exit: end.map(|e| (e, if one { g[0].5 } else { avg * (1.0 + r) })) });
    }
    out
}

/// "이름" = 0 도 na 도 아님, "이름>수"·"이름<수"·"이름>이름2" = 견줌.
type Test = (usize, Option<(bool, Result<usize, f64>)>);
fn read(names: &[&str], s: &str) -> Result<Test, String> {
    let col = |n: &str| names.iter().position(|x| *x == n.trim()).ok_or_else(|| format!("plot {:?} 가 없음 — 있는 것: {}", n.trim(), names.join(" · ")));
    if let Ok(k) = col(s) { return Ok((k, None)) }      // 이름에 부등호가 든 plot
    match s.split_once(['>', '<']) { None => col(s).map(|k| (k, None)), Some((a, b)) => Ok((col(a)?, Some((s.contains('>') && !a.contains('<'), match b.trim().parse::<f64>() { Ok(x) if x.is_finite() => Err(x), _ => Ok(col(b)?) })))) }
}
/// indicator() 의 plot 조건 → 다음 시가에 사고파는 거래. 조건이 빈 글이면 그쪽은 없다. 닫는 때 = exit · 반대 신호(그 자리에서 뒤집는다) · hold 봉(0 = 없음).
pub fn columns<A: Script>(b: &Bars, make: impl FnOnce(Sym, &str, Rc<dyn Feed>) -> A, long: &str, short: &str, exit: &str, hold: usize) -> Signals {
    let go = || -> Result<Vec<Fill>, String> {
        let (s, v) = play(b, make)?;
        let (w, names) = (s.plots().len(), s.plots());
        let on = |s: &str| -> Result<Vec<bool>, String> {
            if s.is_empty() { return Ok(vec![false; b.t.len()]) }
            let (a, c) = read(names, s)?;
            Ok(v.chunks(w).map(|r| match c { None => r[a].is_finite() && r[a] != 0.0, Some((more, x)) => { let y = match x { Ok(k) => r[k], Err(x) => x }; if more { r[a] > y } else { r[a] < y } } }).collect())
        };
        let (l, s, x) = (on(long)?, on(short)?, on(exit)?);
        let mut out: Vec<Fill> = vec![];
        for k in 1..b.t.len() {
            let want = l[k - 1] as i8 - s[k - 1] as i8;
            if let Some(f) = out.last_mut().filter(|f| f.exit.is_none()) { if x[k - 1] || want == -f.side || (hold > 0 && k - f.entry.0 >= hold) { f.exit = Some((k, b.o[k])) } }
            if want != 0 && !x[k - 1] && out.last().is_none_or(|f| f.exit.is_some()) { out.push(Fill { side: want, entry: (k, b.o[k]), exit: None }) }
        }
        Ok(out)
    };
    match go() { Ok(f) => Signals { fills: Some(f), ..Default::default() }, Err(stop) => Signals { stop, ..Default::default() } }
}
