//! 후보 = 파일 하나(신호 함수 + 매개변수 표). 새 후보는 파일을 더하고 아래 두 줄에 적는다.
//! 후보 파일은 체결·비용·파일 읽기를 하지 않고 종목 이름을 쓰지 않는다(rust/at-engines/tests/house_rules.rs 가 본다).
use crate::data::Bars;
use crate::sim::{Rules, Signals};

/// Public candidates; `all()` lists the private ones (private/, M107.2) first, then these.
pub static ALL: &[&Candidate] = &[];
#[cfg(private)]
mod private;
#[cfg(private)]
fn private() -> &'static [&'static Candidate] { private::ALL }
#[cfg(not(private))]
fn private() -> &'static [&'static Candidate] { &[] }
/// Candidates written in Rust, private ones first.
pub fn coded() -> impl Iterator<Item = &'static Candidate> { private().iter().chain(ALL).copied() }
/// Every candidate: the coded ones, then the strategy files (strategies/).
pub fn all() -> impl Iterator<Item = &'static Candidate> { coded().chain(crate::plugins::candidates()) }

/// 매개변수 한 벌. tf = 이 주기에서만("" = 아무 주기나), p = 신호 함수가 받는 값.
pub struct Set { pub name: &'static str, pub tf: &'static str, pub p: [f64; 4], pub rules: Rules }
/// market = "spot"·"perp" 에서만("" = 둘 다). signal = 끝난 봉들 → 봉마다의 신호. k 번째 신호는 k 번째 봉까지만 보고 정한다.
pub struct Candidate { pub id: &'static str, pub what: &'static str, pub market: &'static str, pub sets: &'static [Set], pub signal: fn(&Bars, &[f64; 4]) -> Signals }

impl Candidate {
    /// Why this market and interval are not for it.
    pub fn not_for(&self, market: &str, tf: &str) -> Option<String> {
        if !self.market.is_empty() && self.market != market { return Some(format!("the candidate runs only on {}", self.market)) }
        (!self.sets.iter().any(|s| s.tf.is_empty() || s.tf == tf)).then(|| format!("the candidate runs only on {} bars", self.sets.iter().map(|s| s.tf).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>().join("·")))
    }
}
pub fn find(id: &str) -> Option<&'static Candidate> { all().find(|c| c.id == id) }
