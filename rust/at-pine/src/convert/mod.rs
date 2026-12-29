//! Pine v5·v6 → Rust 변환기. 원문 → 토큰(lex) → 나무(parse) → 형·상태·읽고 쓰는 것이 붙은 문장(lower) → 판단에 닿는 것만 골라 코드(emit).
//! 판단 = strategy.* 주문과 plot·plotshape·plotchar·alertcondition 의 값. 거기 닿지 않는 그림·표·글은 버리고 목록을 남긴다.
//! 모르는 이름·문법·인자와, 버린 것의 값이 판단으로 흘러드는 것은 줄 번호와 까닭을 적고 거부한다.
mod emit;
mod lex;
mod lower;
mod parse;
mod table;

#[derive(Clone, Debug, PartialEq)]
pub struct Fail { pub line: u32, pub why: String }
impl Fail { pub fn new(line: u32, why: impl Into<String>) -> Fail { Fail { line, why: why.into() } } }
impl std::fmt::Display for Fail { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "{}줄: {}", self.line, self.why) } }

#[derive(Debug)]
pub struct Out {
    pub code: String, pub version: u32, pub strategy: bool,
    pub plots: Vec<String>,
    /// 버린 것(이름·줄·까닭)과 원문과 다르게 고정한 것.
    pub dropped: Vec<String>,
    /// 입력 이름·형·기본값.
    pub inputs: Vec<(String, &'static str, String)>,
}
/// origin = 생성물 머리말에 적을 원문 이름.
pub fn convert(src: &str, origin: &str) -> Result<Out, Vec<Fail>> {
    let (version, toks) = lex::lex(src).map_err(|e| vec![e])?;
    if !(5..=6).contains(&version) { return Err(vec![Fail::new(1, format!("Pine v{version} — v5·v6 만 옮긴다"))]) }
    let tree = parse::parse(toks).map_err(|e| vec![e])?;
    let l = lower::lower(tree, version).map_err(|e| vec![e])?;
    emit::emit(l, origin)
}
