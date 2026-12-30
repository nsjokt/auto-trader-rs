//! 옮긴 Pine 스크립트와 후보 틀을 잇는다. 스크립트 = 이 폴더의 생성물(at-lab import 가 쓴다), 후보 = candidates/ 의 얇은 파일.
//! strategy() 는 자기 체결(at_pine::broker)을 그대로 거래로, indicator() 는 고른 plot 의 조건을 신호로.
//! 수수료는 at-lab 의 비용만 뺀다(스크립트에 적힌 수수료는 수량 계산에만 쓰인다). 한 포지션 = 한 거래: 나눠 사고판 것은 가장 컸던 명목으로 나눈 수익률.
use crate::data::Bars;
use crate::sim::Signals;
use at_pine::broker::Broker;
use at_pine::play::{Player, Rule};
use at_pine::plugins::Pick;
use at_pine::rt::{Feed, Script, Sym};
use at_pine::Bar;
use std::rc::Rc;

pub use at_pine::play::positions;
pub mod import;
// generated modules below — at-lab import writes one line each

fn play<A: Script>(b: &Bars, make: impl FnOnce(Sym, &str, Rc<dyn Feed>) -> A) -> Result<(A, Vec<f64>), String> {
    let p = Player::new(make, &at_pine::play::tf(b.tf), if b.tick > 0.0 { b.tick } else { b.places() }, &chart(b))?;
    Ok((p.s, p.v))
}
pub(crate) fn chart(b: &Bars) -> Vec<Bar> { (0..b.t.len()).map(|i| Bar { t: b.t[i] * 1000.0, o: b.o[i], h: b.h[i], l: b.l[i], c: b.c[i], v: b.v[i] }).collect() }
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
/// indicator() 의 plot 조건 → 다음 시가에 사고파는 거래. 조건이 빈 글이면 그쪽은 없다. 닫는 때 = exit · 반대 신호(그 자리에서 뒤집는다) · hold 봉(0 = 없음).
pub fn columns<A: Script>(b: &Bars, make: impl FnOnce(Sym, &str, Rc<dyn Feed>) -> A, long: &str, short: &str, exit: &str, hold: usize) -> Signals {
    let go = || {
        let (s, v) = play(b, make)?;
        Ok(Rule::new(s.plots(), &Pick { long: long.into(), short: short.into(), exit: exit.into(), hold })?.fills(&v, s.plots().len(), &b.o))
    };
    match go() { Ok(f) => Signals { fills: Some(f), ..Default::default() }, Err(stop) => Signals { stop, ..Default::default() } }
}
